// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/lane_review_model.ts - P-DIFFNOTE.1 (ADR-0782): the PURE half of "Review changes" on a Fleet lane. The
// engine (lane_review.ts) and the renderer (renderer/lane_review_panel.ts) both use it, so the diff shape, the
// selection rules and the way a note names its lines cannot drift between the two.
//
//   parseUnifiedDiff   `git diff` text -> files of hunks of rows (each row carries its old and new line number)
//   addedFileDiff      an untracked file's text as one all-added hunk
//   selectInHunk       a gutter drag or Shift-drag clamped to ONE hunk and to NOTE_MAX_ROWS rows
//   rangeLabel         "lines 12-14" (new side), or "removed lines 7-8" when the range has only deleted rows
//   noteLocation       the notes list's `file:line` label
//   findRows           where a note's rows sit after a reload (null when the lane changed them since)
//   quoteRow           one row as the prompt quotes it: marker, line number, text (long lines clipped, said so)
//
// DOM-free and node-free: the renderer bundle imports it.

export type ReviewRowKind = "ctx" | "add" | "del";

/** One line of a hunk. `old` is its line number in the base, `new` in the worktree; a deleted row has no new
 *  number and an added row no old one. */
export interface ReviewRow { kind: ReviewRowKind; old: number | null; new: number | null; text: string }

export interface ReviewHunk { header: string; rows: ReviewRow[] }

export type ReviewFileStatus = "modified" | "added" | "deleted" | "untracked";

export interface ReviewFile {
  path: string;
  status: ReviewFileStatus;
  hunks: ReviewHunk[];
  /** Why the file shows no hunks (binary, too large, a link), or that its hunks were cut short. */
  note?: string;
}

export interface LaneReviewView {
  /** The commit the changes are measured against (full sha), or "" when the repository has no commit yet. */
  base: string;
  /** What the base is, in words: "changes since it branched from main (1a2b3c4)" or "uncommitted changes". */
  baseLabel: string;
  files: ReviewFile[];
  /** The diff was longer than the engine shows; the rest is not listed. */
  truncated: boolean;
}

/** GET /api/fleet/review: the lane's changes, or why they cannot be shown. */
export type LaneReviewResult = { ok: true; review: LaneReviewView } | { ok: false; reason: string };

/** One note as the renderer sends it: the file, the exact rows the user selected, and what they wrote. */
export interface ReviewNote { path: string; rows: ReviewRow[]; text: string }

/** The longest range one note may cover. A note is about a few lines; a whole file is a different request. */
export const NOTE_MAX_ROWS = 60;
/** A quoted line longer than this is clipped (minified files), and the quote says it was. */
export const QUOTE_LINE_MAX = 400;
/** Rows one file shows before the rest of it is cut (the note on the file says so). */
export const FILE_MAX_ROWS = 4000;

const HUNK_RE = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/;

/** Undo git's C-style quoting of a path (`"a/x\ty"`), as `core.quotePath=false` still quotes control bytes. */
export function unquoteGitPath(s: string): string {
  if (!s.startsWith("\"") || !s.endsWith("\"") || s.length < 2) return s;
  const body = s.slice(1, -1);
  const bytes: number[] = [];
  const enc = new TextEncoder();
  for (let i = 0; i < body.length; i++) {
    const c = String.fromCodePoint(body.codePointAt(i)!);
    if (c !== "\\") { bytes.push(...enc.encode(c)); i += c.length - 1; continue; }
    const n = body[++i] ?? "";
    if (/[0-7]/.test(n)) {
      const oct = body.slice(i, i + 3);
      bytes.push(parseInt(oct, 8) & 0xff);
      i += oct.length - 1;
      continue;
    }
    const esc: Record<string, number> = { a: 7, b: 8, t: 9, n: 10, v: 11, f: 12, r: 13, "\"": 34, "\\": 92 };
    bytes.push(esc[n] ?? n.charCodeAt(0));
  }
  return new TextDecoder().decode(new Uint8Array(bytes));
}

/** `a/<p>` or `b/<p>` (maybe quoted) to `<p>`; `/dev/null` to null. */
function sidePath(raw: string): string | null {
  const s = unquoteGitPath(raw.replace(/\t.*$/, "").trim());
  if (s === "/dev/null") return null;
  return /^[ab]\//.test(s) ? s.slice(2) : s;
}

/** The path in a `diff --git a/<p> b/<p>` header. With renames off both sides name the same path, so the
 *  unquoted header is `a/` + p + ` b/` + p and p's length follows from the header's. */
function headerPath(rest: string): string {
  if (rest.startsWith("\"")) {
    const end = rest.indexOf("\" ", 1);
    return sidePath(end > 0 ? rest.slice(0, end + 1) : rest) ?? rest;
  }
  const len = (rest.length - 5) / 2;
  return Number.isInteger(len) && len > 0 ? rest.slice(2, 2 + len) : rest.replace(/^a\//, "");
}

/** PURE: `git diff` output (renames off, no color) to files of hunks. Anything that is not a hunk row (mode
 *  lines, index lines, `\ No newline at end of file`) is skipped; a binary change becomes a file with a note. */
export function parseUnifiedDiff(text: string, maxRows = FILE_MAX_ROWS): ReviewFile[] {
  const files: ReviewFile[] = [];
  let file: ReviewFile | null = null;
  let hunk: ReviewHunk | null = null;
  let oldNo = 0, newNo = 0, rows = 0;
  let inHunks = false; // past this file's first @@: a row like "--- x" or "+++ y" is content, never a header
  let minus: string | null | undefined, plus: string | null | undefined;
  const settlePaths = (): void => {
    if (!file) return;
    if (minus === null && plus) { file.status = "added"; file.path = plus; }
    else if (plus === null && minus) { file.status = "deleted"; file.path = minus; }
    else if (plus) file.path = plus;
  };
  for (const line of text.split("\n")) {
    if (line.startsWith("diff --git ")) {
      file = { path: headerPath(line.slice(11)), status: "modified", hunks: [] };
      files.push(file);
      hunk = null; rows = 0; inHunks = false; minus = undefined; plus = undefined;
      continue;
    }
    if (!file) continue;
    if (!inHunks) {
      if (line.startsWith("new file mode")) { file.status = "added"; continue; }
      if (line.startsWith("deleted file mode")) { file.status = "deleted"; continue; }
      if (line.startsWith("--- ")) { minus = sidePath(line.slice(4)); continue; }
      if (line.startsWith("+++ ")) { plus = sidePath(line.slice(4)); settlePaths(); continue; }
      if (line.startsWith("Binary files ")) { file.note = "Binary file, not shown."; continue; }
    }
    const h = HUNK_RE.exec(line);
    if (h) {
      inHunks = true;
      if (rows >= maxRows) { hunk = null; continue; }
      oldNo = Number(h[1]); newNo = Number(h[2]);
      hunk = { header: line, rows: [] };
      file.hunks.push(hunk);
      continue;
    }
    if (!hunk) continue;
    const mark = line[0];
    if (mark !== " " && mark !== "+" && mark !== "-") continue; // "\ No newline at end of file", the trailing ""
    if (rows >= maxRows) {
      file.note = `Only the first ${maxRows} lines of this file's changes are shown.`;
      hunk = null;
      continue;
    }
    const body = line.slice(1).replace(/\r$/, "");
    if (mark === " ") hunk.rows.push({ kind: "ctx", old: oldNo++, new: newNo++, text: body });
    else if (mark === "+") hunk.rows.push({ kind: "add", old: null, new: newNo++, text: body });
    else hunk.rows.push({ kind: "del", old: oldNo++, new: null, text: body });
    rows++;
  }
  for (const f of files) f.hunks = f.hunks.filter((x) => x.rows.length > 0);
  return files;
}

/** PURE: an untracked file as one all-added hunk (git has no diff for it). */
export function addedFileDiff(path: string, text: string, maxRows = FILE_MAX_ROWS): ReviewFile {
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  if (lines.length && lines[lines.length - 1] === "") lines.pop();
  const shown = lines.slice(0, maxRows);
  const file: ReviewFile = { path, status: "untracked", hunks: [] };
  if (shown.length) file.hunks.push({ header: `@@ -0,0 +1,${shown.length} @@`, rows: shown.map((t, i) => ({ kind: "add", old: null, new: i + 1, text: t })) });
  else file.note = "Empty file.";
  if (lines.length > maxRows) file.note = `Only the first ${maxRows} lines of this file are shown.`;
  return file;
}

/** PURE: the rows a gutter drag (or Shift-drag) from `anchor` to `focus` selects, both row indices in ONE hunk of
 *  `len` rows. A focus that left the hunk arrives as `focus` with `beyond` = 1 (past its end) or -1 (before its
 *  start) and pins to that edge: a note never spans two hunks, because the lines between them are not in the
 *  diff and could not be quoted. The range is then capped at NOTE_MAX_ROWS, keeping the anchor and giving up the
 *  far end of the drag. */
export function selectInHunk(len: number, anchor: number, focus: number, beyond: -1 | 0 | 1 = 0, maxRows = NOTE_MAX_ROWS): { from: number; to: number } {
  if (len <= 0) return { from: 0, to: -1 };
  const clamp = (n: number): number => Math.min(len - 1, Math.max(0, Math.trunc(Number.isFinite(n) ? n : 0)));
  const a = clamp(anchor);
  let f = beyond > 0 ? len - 1 : beyond < 0 ? 0 : clamp(focus);
  const cap = Math.max(1, Math.trunc(maxRows));
  if (f - a >= cap) f = a + cap - 1;
  if (a - f >= cap) f = a - cap + 1;
  return { from: Math.min(a, f), to: Math.max(a, f) };
}

const span = (nums: number[], one: string, many: string): string => {
  const lo = Math.min(...nums), hi = Math.max(...nums);
  return lo === hi ? `${one} ${lo}` : `${many} ${lo}-${hi}`;
};

/** PURE: how a note names its lines. The worktree's numbers when the range has any line still in the file;
 *  only deleted rows name the base's numbers, said as removed. */
export function rangeLabel(rows: readonly Pick<ReviewRow, "old" | "new">[]): string {
  const fresh = rows.map((r) => r.new).filter((n): n is number => n !== null);
  if (fresh.length) return span(fresh, "line", "lines");
  const gone = rows.map((r) => r.old).filter((n): n is number => n !== null);
  return gone.length ? span(gone, "removed line", "removed lines") : "no lines";
}

/** PURE: a note's place as the notes list shows it, `file:line` style: `src/a.ts:12` or `src/a.ts:12-14` on the
 *  worktree side, `src/a.ts (removed 7-8)` when only deleted rows are covered. */
export function noteLocation(path: string, rows: readonly Pick<ReviewRow, "old" | "new">[]): string {
  const fresh = rows.map((r) => r.new).filter((n): n is number => n !== null);
  const nums = fresh.length ? fresh : rows.map((r) => r.old).filter((n): n is number => n !== null);
  if (!nums.length) return path;
  const lo = Math.min(...nums), hi = Math.max(...nums);
  const at = lo === hi ? `${lo}` : `${lo}-${hi}`;
  return fresh.length ? `${path}:${at}` : `${path} (removed ${at})`;
}

/** PURE: the first line a note sorts by (its worktree line, else its base line). */
export function firstLine(rows: readonly Pick<ReviewRow, "old" | "new">[]): number {
  let best = Number.POSITIVE_INFINITY;
  for (const r of rows) { const n = r.new ?? r.old; if (n !== null && n < best) best = n; }
  return best;
}

/** PURE: where a note's rows sit in a (re)loaded diff: the same file, one hunk holding the same rows in a run (kind,
 *  numbers and text). Null when the lane changed those lines since; the note keeps the quote the user saw. */
export function findRows(files: readonly ReviewFile[], path: string, rows: readonly ReviewRow[]): { file: number; hunk: number; from: number; to: number } | null {
  if (!rows.length) return null;
  const same = (a: ReviewRow, b: ReviewRow): boolean => a.kind === b.kind && a.old === b.old && a.new === b.new && a.text === b.text;
  for (let f = 0; f < files.length; f++) {
    if (files[f]!.path !== path) continue;
    const hunks = files[f]!.hunks;
    for (let h = 0; h < hunks.length; h++) {
      const hr = hunks[h]!.rows;
      for (let s = 0; s + rows.length <= hr.length; s++) {
        if (rows.every((r, k) => same(r, hr[s + k]!))) return { file: f, hunk: h, from: s, to: s + rows.length - 1 };
      }
    }
  }
  return null;
}

/** PURE: one row as the prompt quotes it: `+ 13 | text` (added), `- 9 | text` (removed), `  12 | text` (context).
 *  An added or context row carries its worktree number, a removed row its base number. */
export function quoteRow(r: ReviewRow): string {
  const mark = r.kind === "add" ? "+" : r.kind === "del" ? "-" : " ";
  const n = r.kind === "del" ? r.old : r.new;
  const text = r.text.length > QUOTE_LINE_MAX ? `${r.text.slice(0, QUOTE_LINE_MAX)} [line clipped at ${QUOTE_LINE_MAX} characters]` : r.text;
  return `${mark} ${n ?? "?"} | ${text}`;
}
