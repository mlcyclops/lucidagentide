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

import { closeSync, existsSync as realExists, openSync, readSync, readdirSync as realReaddir, readFileSync as realRead, statSync as realStat } from "node:fs";
import { join } from "node:path";

export interface SubagentIo {
  exists: (p: string) => boolean;
  readText: (p: string) => string;
  list: (dir: string) => string[];
  mtime: (p: string) => number;
  size: (p: string) => number;
  /** Part of a file, so a transcript of many megabytes is never read whole. Absent: the text is cut after reading. */
  readRange?: (p: string, start: number, length: number) => string;
}
export const REAL_IO: SubagentIo = {
  exists: realExists,
  readText: (p) => realRead(p, "utf8"),
  list: (dir) => realReaddir(dir),
  mtime: (p) => { try { return realStat(p).mtimeMs; } catch { return 0; } },
  size: (p) => { try { return realStat(p).size; } catch { return 0; } },
  readRange: (p, start, length) => {
    const fd = openSync(p, "r");
    try { const b = Buffer.alloc(length); return b.toString("utf8", 0, readSync(fd, b, 0, length, start)); } finally { closeSync(fd); }
  },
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
  agent: string;        // P-RAIL.AGENTS2: the kind of agent omp started ("task", "scout"); "" when not recorded
  counts: ToolCounts;   // P-RAIL.AGENTS2: what its tool calls were
}

/** P-RAIL.AGENTS2: tool calls by what they did. */
export interface ToolCounts { read: number; edit: number; run: number; other: number }
const COUNT_AS: Record<string, keyof ToolCounts> = { read: "read", grep: "read", glob: "read", lsp: "read", web_search: "read", edit: "edit", write: "edit", ast_edit: "edit", bash: "run", eval: "run" };
/** Counted on the raw line: inside a tool's output the same words have escaped quotes, so they never match. */
export function countTools(jsonl: string): ToolCounts {
  const n: ToolCounts = { read: 0, edit: 0, run: 0, other: 0 };
  for (const m of jsonl.matchAll(/"type":"toolCall"(?:,"id":"[^"]*")?,"name":"([^"]+)"/g)) n[COUNT_AS[m[1]!] ?? "other"]++;
  return n;
}

const STEP_CAP = 12;
const LABEL_CAP = 180;
const ASSIGN_CAP = 240;
/** Transcripts grow with tool results; only the tail matters for "what is it doing NOW". */
const TAIL_BYTES = 2 * 1024 * 1024;
/** ...and the head, for the session line, the agent's kind and its assignment. */
const HEAD_BYTES = 256 * 1024;

/** A transcript's text: whole, or its head and its tail when it is large. The line cut at each end is dropped. */
export function transcriptText(file: string, size: number, io: SubagentIo): string {
  if (size <= TAIL_BYTES) return io.readText(file);
  const from = Math.max(HEAD_BYTES, size - TAIL_BYTES);
  let head: string, tail: string;
  if (io.readRange) { head = io.readRange(file, 0, HEAD_BYTES); tail = io.readRange(file, from, size - from); }
  else { const all = io.readText(file); head = all.slice(0, HEAD_BYTES); tail = all.slice(from); }
  return `${head.slice(0, head.lastIndexOf("\n") + 1)}${tail.slice(tail.indexOf("\n") + 1)}`;
}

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
    if (!f.endsWith(".jsonl")) continue;
    const at = io.mtime(join(dir, f));
    if (at < since) continue;
    lastWriteAt = Math.max(lastWriteAt, at);
    if (!io.exists(join(dir, `${f.slice(0, -6)}.md`))) live++;
  }
  return { lastWriteAt, live };
}

const PARSED_MAX = 4000;
const parsedRuns = new Map<string, { size: number; lastAt: number; parsed: Omit<SubagentRun, "name" | "done" | "lastAt" | "endedAt"> }>();

/** List the live/finished subagent runs behind a parent session file. Missing dir / no runs → []
 *  (a parent that never delegated simply has no artifacts dir - that is not an error). */
export function listSubagentRuns(sessionFile: string | null | undefined, io: SubagentIo = REAL_IO): SubagentRun[] {
  return [...subagentRuns(sessionFile, io)].sort((a, b) => a.name.localeCompare(b.name));
}

/** The same, one run at a time and in no order, so a reader of many can let other work in between. Runs last written
 *  before `since` are passed over unread. */
export function* subagentRuns(sessionFile: string | null | undefined, io: SubagentIo = REAL_IO, since = 0): Generator<SubagentRun> {
  const dir = subagentArtifactsDir(sessionFile);
  if (!dir || !io.exists(dir)) return;
  let entries: string[];
  try { entries = io.list(dir); } catch { return; }
  for (const f of entries) {
    if (!f.endsWith(".jsonl")) continue;
    const file = join(dir, f);
    const name = f.slice(0, -6);
    try {
      const lastAt = io.mtime(file);
      if (lastAt < since) continue;
      const size = io.size(file);
      // P-RAIL.AGENTS2: the Agents panel polls every agent's runs, most of them long finished. One that did not
      // change is not read again. Only the real disk is remembered (a test's io has its own files).
      const hit = io === REAL_IO ? parsedRuns.get(file) : undefined;
      let parsed = hit?.size === size && hit.lastAt === lastAt ? hit.parsed : null;
      if (!parsed) {
        const text = transcriptText(file, size, io);
        parsed = { startedAt: transcriptStartedAt(text), agent: /"type":"session_init"[^\n]*?"agent":"([\w-]{1,60})"/.exec(text)?.[1] ?? "", counts: countTools(text), ...parseSubagentTranscript(text) };
        if (io === REAL_IO) {
          if (parsedRuns.size >= PARSED_MAX) parsedRuns.clear();
          parsedRuns.set(file, { size, lastAt, parsed });
        }
      }
      const md = join(dir, `${name}.md`);
      const done = io.exists(md);
      yield { name, done, lastAt, endedAt: done ? io.mtime(md) : 0, ...parsed };
    } catch { /* unreadable transcript - skip the run, never the list */ }
  }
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
