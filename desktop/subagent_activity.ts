// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/subagent_activity.ts — P-TASK.5 (ADR-0180): LIVE subagent activity for the delegation card.
//
// omp's task tool persists EACH subtask as its OWN session transcript: for a parent session at
// `<dir>/<stamp>_<id>.jsonl`, subtask transcripts land in the sibling directory `<dir>/<stamp>_<id>/`
// as `<GeneratedName>.jsonl`, with `<GeneratedName>.md` written when the subtask finishes (see
// vendor task/index.ts: `artifactsDir = sessionFile.slice(0, -6)`). Until now the delegation card
// showed only the static assignments - the actual thinking/tools of each subagent were invisible.
// This module reads those transcripts into a compact, bounded activity view the card can poll.
//
// Boundaries: READ-ONLY, path-confined (derives ONLY from the resolved parent session file - the
// route never accepts arbitrary paths), corrupt-tolerant (a torn line contributes nothing), bounded
// (steps capped, labels clipped, big transcripts tail-read). Transcript text is model/tool output -
// the renderer esc()'s every label; nothing here ever re-enters a prompt.

import { existsSync as realExists, readdirSync as realReaddir, readFileSync as realRead, statSync as realStat } from "node:fs";
import { join } from "node:path";

export interface SubagentIo {
  exists: (p: string) => boolean;
  readText: (p: string) => string;
  list: (dir: string) => string[];
  mtime: (p: string) => number;
  size: (p: string) => number;
}
const REAL_IO: SubagentIo = {
  exists: realExists,
  readText: (p) => realRead(p, "utf8"),
  list: (dir) => realReaddir(dir),
  mtime: (p) => { try { return realStat(p).mtimeMs; } catch { return 0; } },
  size: (p) => { try { return realStat(p).size; } catch { return 0; } },
};

export interface SubagentStep { kind: "thinking" | "tool" | "text"; tool?: string; label: string }
export interface SubagentRun {
  name: string;         // the generated subtask name (transcript filename minus .jsonl)
  done: boolean;        // the sibling <name>.md output exists
  lastAt: number;       // transcript mtime (ms)
  startedAt: number;    // P-PROGRESS.2: the transcript's `session` line timestamp (ms); 0 when unreadable
  endedAt: number;      // P-PROGRESS.2: the <name>.md mtime (ms) once done; 0 while running
  assignment: string;   // the subtask's own first user message (its assignment), clipped
  model: string | null;
  tools: number;        // total tool calls so far
  steps: SubagentStep[]; // the LAST few notable steps (thinking / tool / text), oldest→newest
}

const STEP_CAP = 12;
const LABEL_CAP = 180;
const ASSIGN_CAP = 240;
/** Transcripts grow with tool results; only the tail matters for "what is it doing NOW". */
const TAIL_BYTES = 2 * 1024 * 1024;

/** Mirror of omp's rule (task/index.ts): the subtask artifacts dir is the parent session file minus
 *  its `.jsonl` extension. Null for anything that isn't a .jsonl session path. */
export function subagentArtifactsDir(sessionFile: string | null | undefined): string | null {
  if (!sessionFile || !/\.jsonl$/i.test(sessionFile)) return null;
  return sessionFile.slice(0, -6);
}

const clip = (s: unknown, n: number): string => {
  const t = String(s ?? "").replace(/\s+/g, " ").trim();
  return t.length > n ? `${t.slice(0, n - 1)}…` : t;
};

/** A run of one character this long is a model stuck in a loop, not prose (a local model on a mismatched
 *  chat template streamed 4,096 "!" per message until its token cap). */
const DEGENERATE_RUN = /(\S)\1{63,}/u;

/** A thinking/text step's label. Degenerate output names the failure instead of quoting it, so the
 *  card says what went wrong rather than painting a row of "!!!!". */
function proseLabel(text: string): string {
  const run = DEGENERATE_RUN.exec(text);
  if (run) return `model output degenerated ("${run[1]}" repeated ${run[0].length.toLocaleString("en-US")} times)`;
  return clip(text, LABEL_CAP);
}

/** A tool call's one-line label: the model's own intent note when present (omp now sends it as `i`;
 *  older transcripts carry `_i`), else the most path/command-shaped argument. */
function toolLabel(args: Record<string, unknown> | undefined): string {
  if (!args || typeof args !== "object") return "";
  for (const k of ["i", "_i", "path", "file_path", "command", "url", "pattern", "query", "title"]) {
    const v = (args as Record<string, unknown>)[k];
    if (typeof v === "string" && v.trim()) return clip(v, 120);
  }
  const firstStr = Object.values(args).find((v) => typeof v === "string" && (v as string).trim());
  return clip(firstStr ?? "", 120);
}

/** The executor wraps the assignment in a fixed preamble - show the user the assignment itself. */
function trimAssignment(text: string): string {
  return clip(text.replace(/^Complete the assignment below, thoroughly:\s*/i, ""), ASSIGN_CAP);
}

/** Parse ONE subtask transcript (JSONL text) into the bounded activity view. Corrupt-tolerant. */
export function parseSubagentTranscript(jsonl: string, maxSteps = STEP_CAP): { assignment: string; model: string | null; tools: number; steps: SubagentStep[] } {
  let assignment = "";
  let model: string | null = null;
  let tools = 0;
  const steps: SubagentStep[] = [];
  const push = (s: SubagentStep) => { if (s.label) { steps.push(s); if (steps.length > maxSteps) steps.shift(); } };
  for (const ln of jsonl.split("\n")) {
    if (!ln.trim()) continue;
    let o: { type?: string; model?: string; message?: { role?: string; content?: unknown } };
    try { o = JSON.parse(ln); } catch { continue; } // torn/corrupt line - contributes nothing
    if (o.type === "model_change" && typeof o.model === "string") { model = o.model; continue; }
    if (o.type !== "message" || !o.message) continue;
    const { role, content } = o.message;
    if (!Array.isArray(content)) continue;
    if (role === "user" && !assignment) {
      const t = content.find((c) => (c as { type?: string })?.type === "text") as { text?: string } | undefined;
      if (t?.text) assignment = trimAssignment(t.text);
      continue;
    }
    if (role !== "assistant") continue;
    for (const c of content as { type?: string; thinking?: string; text?: string; name?: string; arguments?: Record<string, unknown> }[]) {
      if (c?.type === "thinking" && c.thinking) push({ kind: "thinking", label: proseLabel(c.thinking) });
      else if (c?.type === "toolCall") { tools += 1; push({ kind: "tool", tool: clip(c.name, 30) || "tool", label: toolLabel(c.arguments) || (c.name === "yield" ? "result" : "") }); } // a structured yield ({ data: {...} }) has no string argument; it is still the run's final step
      else if (c?.type === "text" && c.text) push({ kind: "text", label: proseLabel(c.text) });
    }
  }
  return { assignment, model, tools, steps };
}

/** P-PROGRESS.2: when the run began, from omp's `session` header line (one of the first few lines). Only
 *  the head is scanned, so a big transcript costs nothing extra. 0 when absent or unparsable. */
export function transcriptStartedAt(jsonl: string): number {
  for (const ln of jsonl.slice(0, 16 * 1024).split("\n", 8)) {
    if (!ln.includes("\"session\"")) continue;
    try {
      const o = JSON.parse(ln) as { type?: string; timestamp?: unknown };
      if (o.type !== "session" || typeof o.timestamp !== "string") continue;
      const t = Date.parse(o.timestamp);
      return Number.isFinite(t) ? t : 0;
    } catch { /* a torn head line is not a start time */ }
  }
  return 0;
}

/** P-LIVENESS.1 (ADR-0418): the cheap liveness read of a parent's subagent runs written since `since`:
 *  the newest transcript write and how many runs have no result file yet. readdir + stat only, no
 *  transcript reads, so it can run on every pulse sample. Missing dir / unreadable → nothing. */
export function subagentPulse(sessionFile: string | null | undefined, since: number, io: SubagentIo = REAL_IO): { lastWriteAt: number; live: number } {
  const none = { lastWriteAt: 0, live: 0 };
  const dir = subagentArtifactsDir(sessionFile);
  if (!dir || !io.exists(dir)) return none;
  let entries: string[];
  try { entries = io.list(dir); } catch { return none; }
  let lastWriteAt = 0;
  let live = 0;
  for (const f of entries) {
    if (!f.endsWith(".jsonl") || f === "changes.jsonl") continue; // omp's record of changed files, not a sub-agent
    const at = io.mtime(join(dir, f));
    if (at < since) continue;
    lastWriteAt = Math.max(lastWriteAt, at);
    if (!io.exists(join(dir, `${f.slice(0, -6)}.md`))) live++;
  }
  return { lastWriteAt, live };
}

/** List the live/finished subagent runs behind a parent session file. Missing dir / no runs → []
 *  (a parent that never delegated simply has no artifacts dir - that is not an error). */
export function listSubagentRuns(sessionFile: string | null | undefined, io: SubagentIo = REAL_IO): SubagentRun[] {
  const dir = subagentArtifactsDir(sessionFile);
  if (!dir || !io.exists(dir)) return [];
  let entries: string[];
  try { entries = io.list(dir); } catch { return []; }
  const runs: SubagentRun[] = [];
  for (const f of entries) {
    if (!f.endsWith(".jsonl")) continue;
    const file = join(dir, f);
    const name = f.slice(0, -6);
    try {
      let text = io.readText(file);
      const startedAt = transcriptStartedAt(text); // before the tail cut: the header line is at the top
      // Tail-read big transcripts: drop everything before the last TAIL_BYTES, then skip the first
      // (possibly torn) line. The parser tolerates the missing head - assignment may be absent then.
      if (io.size(file) > TAIL_BYTES && text.length > TAIL_BYTES) {
        text = text.slice(-TAIL_BYTES);
        text = text.slice(text.indexOf("\n") + 1);
      }
      const parsed = parseSubagentTranscript(text);
      const md = join(dir, `${name}.md`);
      const done = io.exists(md);
      runs.push({ name, done, lastAt: io.mtime(file), startedAt, endedAt: done ? io.mtime(md) : 0, ...parsed });
    } catch { /* unreadable transcript - skip the run, never the list */ }
  }
  return runs.sort((a, b) => a.name.localeCompare(b.name));
}

/** P-WORLDS.TALK1 (ADR-0708): a finished run's report (`<name>.md` beside its transcript), keeping its LAST
 *  `maxChars` characters. Path-confined: a name holding a path separator or `..` reads nothing. Null when the run
 *  has not finished, the file cannot be read, or the name is refused. */
export function readSubagentResult(sessionFile: string | null | undefined, name: string, maxChars: number, io: SubagentIo = REAL_IO): string | null {
  const dir = subagentArtifactsDir(sessionFile);
  if (!dir || !name || /[\\/]/.test(name) || name.includes("..")) return null;
  const md = join(dir, `${name}.md`);
  try {
    if (!io.exists(md)) return null;
    const text = io.readText(md);
    return text.length > maxChars ? text.slice(text.length - maxChars) : text;
  } catch { return null; }
}
