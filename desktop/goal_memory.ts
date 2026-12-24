// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/goal_memory.ts
//
// P-GOAL.3 (ADR-0046): the loop's durable on-disk MEMORY. A markdown file under
// `<workspace>/.omp/loops/` that survives the conversation — Osmani's point that "the model forgets
// everything between runs, so the memory has to be on disk, not in the context. The agent forgets, the
// repo doesn't." The loop appends what each iteration did + the checker's verdict, then the result, so
// the run is auditable on disk and a future P-GOAL.4 can read it back to RESUME from where it stopped.
//
// The loop owns this file (server-side writes), kept in the real loops folder (P-GOAL.15 helpers below).

import { closeSync, constants, fchmodSync, fstatSync, fsyncSync, futimesSync, linkSync, lstatSync, mkdirSync, openSync, readSync, readdirSync, realpathSync, renameSync, unlinkSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, win32 } from "node:path";
import { type LoopRunRecord, parseRunLog, runRecordLine } from "./loop_runlog.ts";

// P-GOAL.15 (ADR-0845): every file here is a regular, single-link file directly in the real
// `<workspace>/.omp/loops` folder (or its `archived` shelf). Links at .omp, loops, archived or the file are
// refused; the workspace path itself may hold links, and a linked ~/.omp is allowed when the workspace is home.

/** Read cap for a report, memory file or run log. */
export const READ_CAP = 8 * 1024 * 1024;
const NOFOLLOW = constants.O_NOFOLLOW ?? 0;
const NONBLOCK = constants.O_NONBLOCK ?? 0;

/** A real (non-link) folder `name` inside `parent`, created when `create`; else null. */
function realDir(parent: string, name: string, create: boolean, allowLink = false): string | null {
  const dir = join(parent, name);
  try {
    const st = lstatSync(dir);
    if (st.isSymbolicLink()) return allowLink && statDir(dir) ? realpathSync(dir) : null;
    return st.isDirectory() ? dir : null;
  } catch {
    if (!create) return null;
    try { mkdirSync(dir); return dir; } catch { return null; }
  }
}
function statDir(dir: string): boolean { try { return lstatSync(realpathSync(dir)).isDirectory(); } catch { return false; } }

/** The real `.omp/loops` folder (or its `archived` shelf) of `workspace`, or null. */
function loopsDir(workspace: string, create: boolean, archived = false): string | null {
  let ws: string;
  try { ws = realpathSync(workspace); } catch { return null; }
  let home = "";
  try { home = realpathSync(homedir()); } catch { /* no home */ }
  const omp = realDir(ws, ".omp", create, ws === home);
  const loops = omp && realDir(omp, "loops", create);
  return loops && archived ? realDir(loops, "archived", create) : loops;
}

/** Split a workspace-relative rel into its shelf and file name: only `.omp/loops/<name>` or
 *  `.omp/loops/archived/<name>`. */
function parseRel(rel: string): { archived: boolean; name: string } | null {
  const parts = String(rel ?? "").split(/[\\/]+/);
  if (parts[0] !== ".omp" || parts[1] !== "loops") return null;
  const archived = parts.length === 4 && parts[2] === "archived";
  if (parts.length !== 3 && !archived) return null;
  const name = parts[parts.length - 1];
  return name && name !== "." && name !== ".." ? { archived, name } : null;
}

/** Open `name` in `dir` without following a link; the handle must be a regular file, with one link
 *  unless it is opened only to read. */
function openIn(dir: string, name: string, flags: number): number {
  const readOnly = (flags & (constants.O_WRONLY | constants.O_RDWR)) === 0;
  const path = join(dir, name);
  let pre: ReturnType<typeof lstatSync> | null = null;
  if (!NOFOLLOW) { // Windows: compare the path before and after opening (junctions count as links)
    try { pre = lstatSync(path); } catch { /* created below */ }
    if (pre?.isSymbolicLink()) throw new Error("link");
  }
  const fd = openSync(path, flags | NOFOLLOW | NONBLOCK, 0o644);
  try {
    const st = fstatSync(fd);
    if (!st.isFile() || (!readOnly && st.nlink !== 1)) throw new Error("not a plain file");
    if (!NOFOLLOW) {
      const post = lstatSync(path);
      if (post.isSymbolicLink() || post.dev !== st.dev || post.ino !== st.ino || (pre && (pre.dev !== st.dev || pre.ino !== st.ino))) throw new Error("changed");
    }
    return fd;
  } catch (e) { closeSync(fd); throw e; }
}

/** Read an open file up to READ_CAP. Over the cap: null, or with `tail` the last READ_CAP bytes from
 *  the first full line. */
function readFd(fd: number, tail = false): Buffer | null {
  const size = fstatSync(fd).size;
  if (size > READ_CAP && !tail) return null;
  const len = Math.min(size, READ_CAP);
  const buf = Buffer.alloc(len);
  let got = 0;
  while (got < len) { const n = readSync(fd, buf, got, len - got, size - len + got); if (n <= 0) break; got += n; }
  const out = buf.subarray(0, got);
  return size > READ_CAP ? out.subarray(out.indexOf(10) + 1) : out;
}

function readIn(dir: string, name: string, tail = false): { text: string; mtimeMs: number } | null {
  try {
    const fd = openIn(dir, name, constants.O_RDONLY);
    try { const buf = readFd(fd, tail); return buf == null ? null : { text: buf.toString("utf8"), mtimeMs: fstatSync(fd).mtimeMs }; } finally { closeSync(fd); }
  } catch { return null; }
}

/** Append to `name` in `dir`, starting on a new line when the file does not end with one. */
function appendIn(dir: string, name: string, data: string, create: boolean): boolean {
  try {
    const fd = openIn(dir, name, constants.O_RDWR | constants.O_APPEND | (create ? constants.O_CREAT : 0));
    try {
      const size = fstatSync(fd).size, last = Buffer.alloc(1);
      if (size > 0 && readSync(fd, last, 0, 1, size - 1) === 1 && last[0] !== 10) data = "\n" + data;
      writeFileSync(fd, data); return true;
    } finally { closeSync(fd); }
  } catch { return false; }
}

/** Write `name` in `dir` whole: a new temp file (exclusive, no-follow) renamed over it. An existing
 *  name that is not a plain single-link file is left alone. */
function writeIn(dir: string, name: string, data: string): boolean {
  const path = join(dir, name);
  try { const st = lstatSync(path); if (!st.isFile() || st.nlink !== 1) return false; } catch { /* new file */ }
  const tmp = join(dir, `.${name}.${process.pid}.${Date.now()}.tmp`);
  try {
    const fd = openSync(tmp, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | NOFOLLOW, 0o644);
    try { writeFileSync(fd, data); } finally { closeSync(fd); }
    renameSync(tmp, path);
    return true;
  } catch { try { unlinkSync(tmp); } catch { /* none */ } return false; }
}

/** Move a plain file between two folders without ever replacing the target: link then unlink, or where
 *  the file system has no hard links, a synced copy (bytes, mode, times) into a new name, then unlink. */
function moveIn(srcDir: string, dstDir: string, name: string): boolean {
  const src = join(srcDir, name);
  const dst = join(dstDir, name);
  try {
    const st = lstatSync(src);
    if (!st.isFile() || st.nlink !== 1) return false;
  } catch { return false; }
  try {
    linkSync(src, dst); // fails when the name exists
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code === "EEXIST" || !copyNew(srcDir, name, dst)) return false;
  }
  try { unlinkSync(src); return true; } catch (e) {
    if ((e as NodeJS.ErrnoException).code === "ENOENT") return true; // the source name is already gone: the report is at dst
    try { unlinkSync(dst); } catch { /* left as is */ }
    return false;
  }
}

/** Copy `name` from `srcDir` into the new file `dst` (which must not exist). The target is removed again
 *  only when this call created it and the copy did not complete. */
function copyNew(srcDir: string, name: string, dst: string): boolean {
  let data: Buffer | null, st: ReturnType<typeof fstatSync>;
  try {
    const sfd = openIn(srcDir, name, constants.O_RDONLY);
    try { data = readFd(sfd); st = fstatSync(sfd); } finally { closeSync(sfd); }
  } catch { return false; }
  if (data == null) return false;
  let fd: number;
  try { fd = openSync(dst, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | NOFOLLOW, 0o600); } catch { return false; }
  try {
    try {
      writeFileSync(fd, data);
      fchmodSync(fd, st.mode & 0o7777);
      futimesSync(fd, st.atime, st.mtime);
      fsyncSync(fd);
    } finally { closeSync(fd); }
    return true;
  } catch { try { unlinkSync(dst); } catch { /* none */ } return false; }
}

/** Finish moves that stopped half way: a report whose active and archived names are the same file, with no
 *  other name, for at least `minAgeMs` keeps its archived name. Run once at start; listing never removes a name. */
export function recoverHalfMoves(workspace: string, minAgeMs = 60_000): void {
  const active = loopsDir(workspace, false);
  const archived = active && loopsDir(workspace, false, true);
  if (!archived) return;
  let files: string[];
  try { files = readdirSync(active); } catch { return; }
  for (const f of files) {
    if (!f.endsWith(".report.md")) continue;
    try {
      const a = lstatSync(join(active, f), { bigint: true }), b = lstatSync(join(archived, f), { bigint: true });
      if (a.isFile() && b.isFile() && a.nlink === 2n && b.nlink === 2n && a.dev === b.dev && a.ino === b.ino && Date.now() - Number(a.ctimeMs) >= minAgeMs) unlinkSync(join(active, f));
    } catch { /* not on both shelves */ }
  }
}

export interface GoalMemory { path: string; rel: string; workspace: string }

/** Append to the memory file only while the loops folder still resolves to the folder it was made in. */
function appendMemory(mem: GoalMemory, data: string): void {
  if (loopsDir(mem.workspace, false) === dirname(mem.path)) appendIn(dirname(mem.path), basename(mem.path), data, false); // best-effort
}

function slugify(s: string): string {
  return s.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40) || "goal";
}

/** Create the memory file and write its header. Returns null if the path is unsafe or unwritable
 *  (the loop still runs — the memory is best-effort durability, never a precondition). */
export function startGoalMemory(workspace: string, id: string, opts: { goal: string; condition: string; command?: string }): GoalMemory | null {
  const dir = loopsDir(workspace, true);
  const file = `${id}-${slugify(opts.goal)}.md`;
  if (!dir || !parseRel(join(".omp", "loops", file))) return null;
  const head =
    `# Goal loop: ${opts.goal}\n\n` +
    `- condition: ${opts.condition}\n` +
    (opts.command ? `- verify: \`${opts.command}\`\n` : "") +
    `- status: running\n\n`;
  return writeIn(dir, file, head) ? { path: join(dir, file), rel: join(".omp", "loops", file), workspace } : null;
}

/** Append one iteration's outcome (the maker's summary + the checker's verdict). */
export function appendGoalIteration(mem: GoalMemory | null, n: number, summary: string, verdict: { done: boolean; reason: string }): void {
  if (!mem) return;
  const body =
    `## Iteration ${n}\n` +
    `${(summary || "(no summary)").trim().slice(0, 1200)}\n\n` +
    `**checker:** ${verdict.done ? "condition met" : "not yet"} · ${verdict.reason}\n\n`;
  appendMemory(mem, body);
}

/** Record the loop's final outcome. */
export function finishGoalMemory(mem: GoalMemory | null, result: string): void {
  if (!mem) return;
  appendMemory(mem, `## Result\n${result}\n`);
}

/** P-GOAL.9 (ADR-0054): write the loop's After-Action Report next to its memory file (same
 *  `<id>-<slug>` stem, `.report.md`). Best-effort like the memory itself — a failed write never
 *  affects the loop's outcome. Returns the workspace-relative path on success, else null. */
export function saveGoalReport(workspace: string, id: string, goal: string, markdown: string): string | null {
  const dir = loopsDir(workspace, true);
  const file = `${id}-${slugify(goal)}.report.md`;
  if (!dir || !parseRel(join(".omp", "loops", file))) return null;
  return writeIn(dir, file, markdown) ? join(".omp", "loops", file) : null;
}

/** P-GOAL.12 (ADR-0057): write a Pre-Flight Audit's Loop Design report under `.omp/loops/`
 *  (`<id>-<slug>.preflight.md`). Best-effort; returns the workspace-relative path or null. */
export function savePreflightReport(workspace: string, id: string, goal: string, markdown: string): string | null {
  const dir = loopsDir(workspace, true);
  const file = `${id}-${slugify(goal)}.preflight.md`;
  if (!dir || !parseRel(join(".omp", "loops", file))) return null;
  return writeIn(dir, file, markdown) ? join(".omp", "loops", file) : null;
}

// ── P-GOAL.14 (ADR-0112): browse PAST After-Action Reports ─────────────────────────────────────────

export interface PastReport { rel: string; id: string; goal: string; outcome: string; updatedAt: number }

/** Extract the goal title + outcome badge from a report's markdown (pure) for the past-AAR list. */
export function summarizeReport(markdown: string): { goal: string; outcome: string } {
  const goal = /^#\s+After-Action Report:\s*(.+)$/m.exec(markdown ?? "")?.[1]?.trim() ?? "loop";
  // The outcome line is the first "**<badge>**" after the title, e.g. "**✅ Goal met** - …".
  const outcome = /\*\*(✅[^*]+|⏹️[^*]+|🛑[^*]+|❗[^*]+)\*\*/.exec(markdown ?? "")?.[1]?.trim() ?? "";
  return { goal: goal.slice(0, 120), outcome };
}

/** List the workspace's saved After-Action Reports (`.omp/loops/<id>-<slug>.report.md`), most-recent
 *  first. Best-effort + confined to the loops root; empty when none. The `id` is the loop id (the same
 *  stem the memory + run-log share). */
export function listGoalReports(workspace: string, limit = 50, archived = false): PastReport[] {
  const dir = loopsDir(workspace, false, archived);
  if (!dir) return [];
  let files: string[];
  try { files = readdirSync(dir); } catch { return []; }
  const out: PastReport[] = [];
  for (const f of files) {
    if (!f.endsWith(".report.md")) continue;
    const r = readIn(dir, f);
    if (!r) continue; // links, FIFOs, oversize and unreadable files are skipped
    const { goal, outcome } = summarizeReport(r.text);
    out.push({ rel: archived ? join(".omp", "loops", "archived", f) : join(".omp", "loops", f), id: f.replace(/-.*$/, ""), goal, outcome, updatedAt: r.mtimeMs });
  }
  out.sort((a, b) => b.updatedAt - a.updatedAt);
  return out.slice(0, Math.max(0, limit));
}

/** Read one saved report's markdown: a file directly in `.omp/loops/` or its `archived/` shelf. */
export function readGoalReport(workspace: string, rel: string): string | null {
  const r = parseRel(rel);
  const dir = r && loopsDir(workspace, false, r.archived);
  return dir ? readIn(dir, r.name)?.text ?? null : null;
}

// P-REPORT.2 (ADR-0117): two-stage lifecycle for AARs - archive (soft), then permanent delete from archive.
// Only a *.report.md, only from the matching shelf; an existing file of the same name is never replaced.
function moveGoalReport(workspace: string, rel: string, toArchive: boolean): boolean {
  const r = parseRel(rel);
  if (!r || r.archived === toArchive || !r.name.endsWith(".report.md")) return false;
  const src = loopsDir(workspace, false, r.archived);
  const dst = src && loopsDir(workspace, toArchive, toArchive);
  return !!dst && moveIn(src, dst, r.name);
}
export function archiveGoalReport(workspace: string, rel: string): boolean { return moveGoalReport(workspace, rel, true); }
export function restoreGoalReport(workspace: string, rel: string): boolean { return moveGoalReport(workspace, rel, false); }
/** Permanent delete - ONLY a *.report.md directly in the real `.omp/loops/archived/` folder. */
export function deleteGoalReport(workspace: string, rel: string): boolean {
  const r = parseRel(rel);
  if (!r?.archived || !r.name.endsWith(".report.md")) return false;
  const dir = loopsDir(workspace, false, true);
  if (!dir) return false;
  try {
    const st = lstatSync(join(dir, r.name));
    if (!st.isFile()) return false;
    unlinkSync(join(dir, r.name));
    return true;
  } catch { return false; } // a missing file → false (honest)
}

// ── P-GOAL.10 (ADR-0055): the cross-run evaluation ledger (`.omp/loops/run-log.jsonl`) ─────────────

const RUN_LOG = "run-log.jsonl";

/** Append one completed loop to the run-log (append-only JSONL). Best-effort: a failed write never
 *  affects the loop. Returns true on success. */
export function appendRunLog(workspace: string, record: LoopRunRecord): boolean {
  const dir = loopsDir(workspace, true);
  return !!dir && appendIn(dir, RUN_LOG, runRecordLine(record) + "\n", true);
}

/** Read the run-log back into records (most-recent first), for the evaluation surface. Empty when the
 *  ledger is missing/unreadable; over READ_CAP only its last READ_CAP bytes are read. Never throws. */
export function readRunLog(workspace: string): LoopRunRecord[] {
  const dir = loopsDir(workspace, false);
  const text = dir ? readIn(dir, RUN_LOG, true)?.text : null;
  if (text == null) return [];
  try { return parseRunLog(text).sort((a, b) => b.ts - a.ts); } catch { return []; }
}

// ── P-GOAL.4: read a memory file back to RESUME a stopped loop ─────────────────

export interface ParsedGoalMemory { goal: string; condition: string; command?: string; iterations: number; succeeded: boolean; result?: string }

/** Pure parser: pull the loop's parameters + progress out of a memory markdown. `succeeded` is true
 *  when the final Result says the goal was met — those loops are NOT resumable. Returns null if the
 *  file isn't a loop-memory record. */
export function parseGoalMemory(content: string): ParsedGoalMemory | null {
  const goal = /^#\s+Goal loop:\s*(.+)$/m.exec(content ?? "")?.[1]?.trim();
  if (!goal) return null;
  const condition = /^-\s*condition:\s*(.+)$/m.exec(content)?.[1]?.trim() ?? "";
  const command = /^-\s*verify:\s*`([^`]+)`/m.exec(content)?.[1]?.trim();
  const iterations = (content.match(/^##\s+Iteration\s+\d+/gm) ?? []).length;
  const result = /##\s+Result\s*\n([\s\S]*?)\s*$/.exec(content)?.[1]?.trim();
  const succeeded = /\bgoal met\b/i.test(result ?? "");
  return { goal, condition, command, iterations, succeeded, result };
}

/** A goal memory file name: `*.md`, not a report or a preflight. */
const isMemoryName = (f: string): boolean => f.endsWith(".md") && !f.endsWith(".report.md") && !f.endsWith(".preflight.md");

/** The loop id of a memory file's rel: its file name up to the first `-`. The rel may use `/` or
 *  `\` on any platform, as `parseRel` reads it (`win32.basename` splits on both). */
export function loopIdOf(rel: string): string { return win32.basename(rel).split("-")[0] ?? ""; }

export interface ResumableLoop { rel: string; goal: string; condition: string; command?: string; iterations: number; updatedAt: number }

/** List incomplete loop-memory files (most-recent first), so a stopped loop can be resumed. */
export function listResumableLoops(workspace: string): ResumableLoop[] {
  const dir = loopsDir(workspace, false);
  if (!dir) return [];
  let files: string[];
  try { files = readdirSync(dir); } catch { return []; }
  const out: ResumableLoop[] = [];
  for (const f of files) {
    if (!isMemoryName(f)) continue;
    const r = readIn(dir, f);
    const parsed = r && parseGoalMemory(r.text);
    if (!parsed || parsed.succeeded) continue; // only loops that did NOT meet their condition
    out.push({ rel: join(".omp", "loops", f), goal: parsed.goal, condition: parsed.condition, command: parsed.command, iterations: parsed.iterations, updatedAt: r.mtimeMs });
  }
  out.sort((a, b) => b.updatedAt - a.updatedAt);
  return out;
}

/** Resolve an existing loop-memory file (confined to `.omp/loops/`), append a "Resumed" marker, and
 *  return the handle + the prior content to inject into the maker prompt. Null if not found / unsafe. */
export function resumeGoalMemory(workspace: string, rel: string): { mem: GoalMemory; prior: string } | null {
  const r = parseRel(rel);
  if (!r || r.archived || !isMemoryName(r.name)) return null;
  const dir = loopsDir(workspace, false);
  if (!dir) return null;
  try {
    const fd = openIn(dir, r.name, constants.O_RDWR | constants.O_APPEND); // one handle: read, then append
    try {
      const prior = readFd(fd)?.toString("utf8");
      if (prior == null || !parseGoalMemory(prior)) return null;
      writeFileSync(fd, `\n## Resumed\n\n`);
      return { mem: { path: join(dir, r.name), rel, workspace }, prior };
    } finally { closeSync(fd); }
  } catch { return null; }
}
