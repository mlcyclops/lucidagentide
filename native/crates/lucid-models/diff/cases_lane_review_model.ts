// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/lane_review_model.ts.
// JSON encoding (the Rust side, tests/differential/lane_review_model.rs, decodes the same way):
// - A ReviewFile's absent `note` is recorded as null.
// - selectInHunk inputs: a number that JSON cannot hold is a string "NaN", "Infinity" or "-Infinity".
// - firstLine: Number.POSITIVE_INFINITY (no row has a number) is recorded as null.
// - findRows: no match is null.
// - Every maxRows is passed explicitly (FILE_MAX_ROWS / NOTE_MAX_ROWS for the TS default).
// - No input or output holds a lone UTF-16 surrogate (serde_json cannot parse one; Rust cannot hold one).
import {
  addedFileDiff, FILE_MAX_ROWS, findRows, firstLine, NOTE_MAX_ROWS, noteLocation, parseUnifiedDiff, QUOTE_LINE_MAX, quoteRow,
  rangeLabel, type ReviewFile, type ReviewRow, selectInHunk, unquoteGitPath,
} from "../../../../desktop/lane_review_model.ts";

type Case = { in: unknown; out: unknown };

const fileOut = (f: ReviewFile): unknown => ({ path: f.path, status: f.status, hunks: f.hunks, note: f.note ?? null });

const num = (v: number | string): number => (v === "NaN" ? Number.NaN : v === "Infinity" ? Number.POSITIVE_INFINITY : v === "-Infinity" ? Number.NEGATIVE_INFINITY : (v as number));

const DIFF = [
  "diff --git a/src/app.ts b/src/app.ts",
  "index 1111111..2222222 100644",
  "--- a/src/app.ts",
  "+++ b/src/app.ts",
  "@@ -1,4 +1,5 @@",
  " import x from 'x';",
  "-const a = 1;",
  "+const a = 2;",
  "+const b = 3;",
  " export { a };",
  " // end",
  "@@ -20,2 +21,2 @@ function tail() {",
  "-  return 1;",
  "+  return 2;",
  "   }",
  "\\ No newline at end of file",
  "diff --git a/docs/new file.md b/docs/new file.md",
  "new file mode 100644",
  "index 0000000..3333333",
  "--- /dev/null",
  "+++ b/docs/new file.md",
  "@@ -0,0 +1,2 @@",
  "+# Title",
  "+--- a horizontal rule, not a header",
  "diff --git a/old.txt b/old.txt",
  "deleted file mode 100644",
  "--- a/old.txt",
  "+++ /dev/null",
  "@@ -1 +0,0 @@",
  "-gone",
  "diff --git a/logo.png b/logo.png",
  "index 4444444..5555555 100644",
  "Binary files a/logo.png and b/logo.png differ",
  "",
].join("\n");

const j = (...l: string[]): string => l.join("\n");

const PARSE_INPUTS: { text: string; maxRows: number }[] = [
  { text: "", maxRows: FILE_MAX_ROWS },
  { text: DIFF, maxRows: FILE_MAX_ROWS },
  { text: DIFF, maxRows: 3 },
  { text: DIFF, maxRows: 6 },
  { text: DIFF, maxRows: 0 },
  { text: DIFF.replace(/\n/g, "\r\n"), maxRows: FILE_MAX_ROWS },
  // lines before the first diff header are ignored
  { text: j("preamble", "@@ -1 +1 @@", "+x", "diff --git a/a b/a", "@@ -1 +1 @@", "-a", "+b"), maxRows: FILE_MAX_ROWS },
  // quoted header, octal UTF-8 and escapes
  { text: j("diff --git \"a/caf\\303\\251 \\\"x\\\".ts\" \"b/caf\\303\\251 \\\"x\\\".ts\"", "@@ -1 +1 @@", "-x", "+y"), maxRows: FILE_MAX_ROWS },
  { text: j("diff --git \"a/tab\\there.ts\" \"b/tab\\there.ts\"", "--- \"a/tab\\there.ts\"", "+++ \"b/tab\\there.ts\"", "@@ -1 +1 @@", "-x", "+y"), maxRows: FILE_MAX_ROWS },
  // quoted header with no closing `" `
  { text: j("diff --git \"a/odd", "@@ -1 +1 @@", "+y"), maxRows: FILE_MAX_ROWS },
  // unquoted unicode paths: the header length rule counts UTF-16 units
  { text: j("diff --git a/日本/ファイル.ts b/日本/ファイル.ts", "Binary files a/x and b/x differ"), maxRows: FILE_MAX_ROWS },
  { text: j("diff --git a/😀 b/xy", "Binary files differ"), maxRows: FILE_MAX_ROWS },
  { text: j("diff --git a/😀 b/😀", "--- a/😀", "+++ b/😀", "@@ -1 +1 @@", "-🙂", "+🙃"), maxRows: FILE_MAX_ROWS },
  // header length rule edge cases
  { text: j("diff --git a/ b/", "@@ -1 +1 @@", "+y"), maxRows: FILE_MAX_ROWS },
  { text: j("diff --git a/x b/yy", "@@ -1 +1 @@", "+y"), maxRows: FILE_MAX_ROWS },
  { text: j("diff --git weird", "@@ -1 +1 @@", "+y"), maxRows: FILE_MAX_ROWS },
  { text: j("diff --git ", "@@ -1 +1 @@", "+y"), maxRows: FILE_MAX_ROWS },
  // Windows-ish backslashes in a path
  { text: j("diff --git a/dir\\sub\\f.ts b/dir\\sub\\f.ts", "--- a/dir\\sub\\f.ts", "+++ b/dir\\sub\\f.ts", "@@ -3,1 +3,1 @@", "-a", "+b"), maxRows: FILE_MAX_ROWS },
  // new file / deleted file via /dev/null without mode lines, timestamps after a tab
  { text: j("diff --git a/n.txt b/n.txt", "--- /dev/null\t2026-01-01", "+++ b/n.txt\t2026-01-02", "@@ -0,0 +1 @@", "+hi"), maxRows: FILE_MAX_ROWS },
  { text: j("diff --git a/d.txt b/d.txt", "--- a/d.txt", "+++ /dev/null", "@@ -1,2 +0,0 @@", "-a", "-b"), maxRows: FILE_MAX_ROWS },
  // CRLF with a tab suffix: `.` stops at \r, so the tab part survives and trim() drops the \r
  { text: "diff --git a/c.txt b/c.txt\r\n--- a/c.txt\tstamp\r\n+++ b/c.txt\tstamp\r\n@@ -1 +1 @@\r\n-a\r\n+b\r\n", maxRows: FILE_MAX_ROWS },
  // only one trailing \r is stripped from a row
  { text: j("diff --git a/r b/r", "@@ -1 +1 @@", "-a\r\r", "+b\r"), maxRows: FILE_MAX_ROWS },
  // `+++ b/` gives an empty path, which is falsy: the path and status stay
  { text: j("diff --git a/e b/e", "--- /dev/null", "+++ b/", "@@ -0,0 +1 @@", "+x"), maxRows: FILE_MAX_ROWS },
  // a `+++` line without `---`
  { text: j("diff --git a/p b/p", "+++ b/q", "@@ -1 +1 @@", "-a", "+b"), maxRows: FILE_MAX_ROWS },
  // both sides /dev/null
  { text: j("diff --git a/z b/z", "--- /dev/null", "+++ /dev/null", "@@ -1 +1 @@", " c"), maxRows: FILE_MAX_ROWS },
  // header-looking rows after the first @@ are content; Binary after @@ is skipped
  { text: j("diff --git a/h b/h", "--- a/h", "+++ b/h", "@@ -1,3 +1,3 @@", "--- x", "+++ y", " +++ z", "Binary files a b", "new file mode 1"), maxRows: FILE_MAX_ROWS },
  // no-newline markers, junk rows and an empty hunk that gets filtered
  { text: j("diff --git a/m b/m", "@@ -1 +1 @@", "\\ No newline at end of file", "@@ -5,2 +5,2 @@ ctx", "-a", "\\ No newline at end of file", "+b", "\\ No newline at end of file", "junk", ""), maxRows: FILE_MAX_ROWS },
  // row cap hit exactly at a hunk boundary: later hunk dropped, no note
  { text: j("diff --git a/k b/k", "@@ -1 +1 @@", "-a", "+b", "@@ -9 +9 @@", "-c", "+d"), maxRows: 2 },
  // row cap hit inside a later hunk: note set
  { text: j("diff --git a/k b/k", "@@ -1 +1 @@", "-a", "+b", "@@ -9 +9 @@", "-c", "+d"), maxRows: 3 },
  // the cap is per file
  { text: j("diff --git a/a b/a", "@@ -1 +1 @@", "+1", "+2", "diff --git a/b b/b", "@@ -1 +1 @@", "+3", "+4"), maxRows: 1 },
  // hunk header variants
  { text: j("diff --git a/v b/v", "@@ -007,0 +0010 @@", "+x", "@@ -1, +1 @@", "+no", "@@ -1 +2,3 @@@ combined?", " y", "@@  -1 +1 @@", "+no2"), maxRows: FILE_MAX_ROWS },
  // unicode content rows, empty rows
  { text: j("diff --git a/u b/u", "@@ -1,3 +1,3 @@", " 😀 emoji", "-é", "+e\u0301", " ", "+"), maxRows: FILE_MAX_ROWS },
  // quoted /dev/null on a side and a quoted unicode path
  { text: j("diff --git \"a/\\346\\227\\245.txt\" \"b/\\346\\227\\245.txt\"", "new file mode 100644", "--- /dev/null", "+++ \"b/\\346\\227\\245.txt\"", "@@ -0,0 +1 @@", "+x"), maxRows: FILE_MAX_ROWS },
];

const UNQUOTE_INPUTS: string[] = [
  "",
  "\"",
  "\"\"",
  "plain/path.ts",
  "\"a/caf\\303\\251 \\\"x\\\".ts\"",
  "\"a/tab\\there.ts\"",
  "\"\\a\\b\\t\\n\\v\\f\\r\\\"\\\\\"",
  "\"unknown \\q \\x41 \\8\"",
  "\"short octal \\1x end\"",
  "\"octal \\101\\102\\103\"",
  "\"big octal \\777\"",
  "\"invalid utf8 \\303 then\"",
  "\"lone \\200\\377 bytes\"",
  "\"trailing backslash \\\"",
  "\"日本語 already\"",
  "\"emoji 😀 raw\"",
  "\"escaped emoji \\😀 here\"",
  "\"escaped accent \\é\"",
  "\"\\357\\273\\277bom first\"",
  "\"mid \\357\\273\\277bom\"",
  "\"dir\\\\sub\\\\f.ts\"",
  "\"unterminated",
  "no quote at start\"",
  "\"\\0\"",
  "\"\\000nul\"",
];

const ADDED_INPUTS: { path: string; text: string; maxRows: number }[] = [
  { path: "notes/todo.md", text: "one\r\ntwo\n", maxRows: FILE_MAX_ROWS },
  { path: "e", text: "", maxRows: FILE_MAX_ROWS },
  { path: "big", text: "a\nb\nc\n", maxRows: 2 },
  { path: "exact", text: "a\nb\n", maxRows: 2 },
  { path: "zero", text: "a\n", maxRows: 0 },
  { path: "zero-empty", text: "", maxRows: 0 },
  { path: "no-eol", text: "a\nb", maxRows: FILE_MAX_ROWS },
  { path: "blank-lines", text: "\n\n\n", maxRows: FILE_MAX_ROWS },
  { path: "lone-cr", text: "a\rb\r\n\r", maxRows: FILE_MAX_ROWS },
  { path: "日本/😀.txt", text: "é\n😀\ne\u0301", maxRows: FILE_MAX_ROWS },
  { path: "dir\\win\\f.txt", text: "x\r\n\r\n", maxRows: FILE_MAX_ROWS },
  { path: "", text: "only", maxRows: 1 },
];

type N = number | string;
const SELECT_INPUTS: { len: number; anchor: N; focus: N; beyond: -1 | 0 | 1; maxRows: N }[] = [
  { len: 10, anchor: 2, focus: 5, beyond: 0, maxRows: NOTE_MAX_ROWS },
  { len: 10, anchor: 5, focus: 2, beyond: 0, maxRows: NOTE_MAX_ROWS },
  { len: 10, anchor: 4, focus: 4, beyond: 0, maxRows: NOTE_MAX_ROWS },
  { len: 6, anchor: 2, focus: 0, beyond: 1, maxRows: NOTE_MAX_ROWS },
  { len: 6, anchor: 3, focus: 5, beyond: -1, maxRows: NOTE_MAX_ROWS },
  { len: 4, anchor: -3, focus: 99, beyond: 0, maxRows: NOTE_MAX_ROWS },
  { len: 4, anchor: "NaN", focus: 1, beyond: 0, maxRows: NOTE_MAX_ROWS },
  { len: 0, anchor: 0, focus: 0, beyond: 0, maxRows: NOTE_MAX_ROWS },
  { len: 0, anchor: 5, focus: 5, beyond: 1, maxRows: 0 },
  { len: 1, anchor: 0, focus: 0, beyond: 1, maxRows: NOTE_MAX_ROWS },
  { len: 180, anchor: 10, focus: 179, beyond: 0, maxRows: NOTE_MAX_ROWS },
  { len: 180, anchor: 179, focus: 0, beyond: 0, maxRows: NOTE_MAX_ROWS },
  { len: 180, anchor: 5, focus: 0, beyond: 1, maxRows: 4 },
  { len: 10, anchor: "Infinity", focus: 9, beyond: 0, maxRows: NOTE_MAX_ROWS },
  { len: 10, anchor: 3, focus: "Infinity", beyond: 0, maxRows: NOTE_MAX_ROWS },
  { len: 10, anchor: 3, focus: "-Infinity", beyond: 0, maxRows: NOTE_MAX_ROWS },
  { len: 10, anchor: 2.9, focus: 7.99, beyond: 0, maxRows: NOTE_MAX_ROWS },
  { len: 10, anchor: -0.5, focus: 9.5, beyond: 0, maxRows: NOTE_MAX_ROWS },
  { len: 100, anchor: 0, focus: 99, beyond: 0, maxRows: "NaN" },
  { len: 100, anchor: 0, focus: 99, beyond: 0, maxRows: "Infinity" },
  { len: 100, anchor: 50, focus: 99, beyond: 0, maxRows: "-Infinity" },
  { len: 100, anchor: 50, focus: 0, beyond: 0, maxRows: 0 },
  { len: 100, anchor: 50, focus: 0, beyond: 0, maxRows: 0.5 },
  { len: 100, anchor: 50, focus: 0, beyond: 0, maxRows: 2.7 },
  { len: 100, anchor: 50, focus: 99, beyond: 0, maxRows: -5 },
  { len: 100, anchor: 50, focus: 0, beyond: -1, maxRows: 10 },
  { len: 100, anchor: 50, focus: 99, beyond: 1, maxRows: 100 },
  { len: 100, anchor: 50, focus: 99, beyond: 1, maxRows: 50 },
  { len: 100, anchor: 50, focus: 99, beyond: 1, maxRows: 49 },
];

type P = { old: number | null; new: number | null };
const ROW_SETS: P[][] = [
  [],
  [{ old: null, new: null }],
  [{ old: 1, new: 1 }],
  [{ old: 2, new: null }],
  [{ old: 2, new: null }, { old: 3, new: null }],
  [{ old: 2, new: null }, { old: null, new: 2 }, { old: null, new: 3 }],
  [{ old: 9, new: null }, { old: 1, new: null }, { old: 5, new: null }],
  [{ old: 7, new: 30 }, { old: 8, new: 10 }, { old: 9, new: 20 }],
  [{ old: null, new: null }, { old: 4, new: null }],
  [{ old: 1, new: 5 }, { old: null, new: null }],
  [{ old: 0, new: 0 }],
  [{ old: 3, new: null }, { old: null, new: 100 }],
  [{ old: 1000000, new: null }, { old: 2, new: 999999 }],
];

const PATHS = ["src/app.ts", "", "日本/😀.ts", "dir\\win\\f.ts", "a b/c d.md"];

const DIFF_FILES = parseUnifiedDiff(DIFF);
const r = (kind: ReviewRow["kind"], old: number | null, n: number | null, text: string): ReviewRow => ({ kind, old, new: n, text });
const DUP_FILES: ReviewFile[] = [
  { path: "a", status: "modified", hunks: [{ header: "@@ -1 +1 @@", rows: [r("ctx", 1, 1, "x"), r("ctx", 1, 1, "x"), r("add", null, 2, "😀")] }] },
  { path: "a", status: "modified", hunks: [{ header: "@@ -1 +1 @@", rows: [r("ctx", 1, 1, "x")] }] },
  { path: "b", status: "added", hunks: [], note: "Empty file." },
  { path: "b", status: "added", hunks: [{ header: "@@ -0,0 +1 @@", rows: [r("add", null, 1, "")] }] },
];

const FIND_INPUTS: { files: ReviewFile[]; path: string; rows: ReviewRow[] }[] = [
  { files: [], path: "a", rows: [] },
  { files: [], path: "a", rows: [r("ctx", 1, 1, "x")] },
  { files: DIFF_FILES, path: "src/app.ts", rows: DIFF_FILES[0]!.hunks[1]!.rows.slice(0, 2) },
  { files: DIFF_FILES, path: "src/app.ts", rows: DIFF_FILES[0]!.hunks[1]!.rows.slice(0, 2).map((x) => ({ ...x, text: `${x.text}!` })) },
  { files: DIFF_FILES, path: "other.ts", rows: DIFF_FILES[0]!.hunks[1]!.rows.slice(0, 1) },
  { files: DIFF_FILES, path: "src/app.ts", rows: [] },
  { files: DIFF_FILES, path: "src/app.ts", rows: DIFF_FILES[0]!.hunks[0]!.rows },
  { files: DIFF_FILES, path: "src/app.ts", rows: DIFF_FILES[0]!.hunks[0]!.rows.slice(4) },
  { files: DIFF_FILES, path: "docs/new file.md", rows: DIFF_FILES[1]!.hunks[0]!.rows.slice(1) },
  { files: DIFF_FILES, path: "src/app.ts", rows: [...DIFF_FILES[0]!.hunks[0]!.rows.slice(5), ...DIFF_FILES[0]!.hunks[1]!.rows.slice(0, 1)] },
  { files: DIFF_FILES, path: "src/app.ts", rows: [r("del", 2, null, "const a = 1;"), r("add", null, 2, "const a = 2;")] },
  { files: DIFF_FILES, path: "src/app.ts", rows: [r("add", 2, 2, "const a = 2;")] },
  { files: DIFF_FILES, path: "src/app.ts", rows: [r("ctx", 1, 1, "import x from 'x';\r")] },
  { files: DUP_FILES, path: "a", rows: [r("ctx", 1, 1, "x")] },
  { files: DUP_FILES, path: "a", rows: [r("ctx", 1, 1, "x"), r("add", null, 2, "😀")] },
  { files: DUP_FILES, path: "b", rows: [r("add", null, 1, "")] },
  { files: DUP_FILES, path: "a", rows: [r("ctx", 1, 1, "x"), r("ctx", 1, 1, "x"), r("add", null, 2, "😀"), r("ctx", 1, 1, "x")] },
];

const QUOTE_INPUTS: ReviewRow[] = [
  r("del", 2, null, "const a = 1;"),
  r("add", null, 2, "const a = 2;"),
  r("ctx", 1, 1, "import x from 'x';"),
  r("add", null, 9, "x".repeat(QUOTE_LINE_MAX + 50)),
  r("add", null, 9, "x".repeat(QUOTE_LINE_MAX)),
  r("add", null, 9, "x".repeat(QUOTE_LINE_MAX + 1)),
  r("ctx", null, null, ""),
  r("del", null, 4, "del with no old"),
  r("add", 4, null, "add with no new"),
  r("ctx", 7, null, "ctx with only old"),
  r("ctx", 0, 0, "zero"),
  r("del", 123456789, null, "日本語 😀 \t tab"),
  // UTF-16 counting: 200 emoji is exactly 400 units (not clipped), 201 is 402 (clipped after 200 emoji)
  r("add", null, 1, "😀".repeat(200)),
  r("add", null, 1, "😀".repeat(201)),
  r("add", null, 1, "😀" + "x".repeat(QUOTE_LINE_MAX)),
  r("add", null, 1, "é".repeat(QUOTE_LINE_MAX + 1)),
  r("add", null, 1, "e\u0301".repeat(201)),
  r("ctx", 1, 1, "trailing\r"),
];

export function cases(): Record<string, Case[]> {
  return {
    unquote_git_path: UNQUOTE_INPUTS.map((s) => ({ in: s, out: unquoteGitPath(s) })),
    parse_unified_diff: PARSE_INPUTS.map((i) => ({ in: i, out: parseUnifiedDiff(i.text, i.maxRows).map(fileOut) })),
    added_file_diff: ADDED_INPUTS.map((i) => ({ in: i, out: fileOut(addedFileDiff(i.path, i.text, i.maxRows)) })),
    select_in_hunk: SELECT_INPUTS.map((i) => ({ in: i, out: selectInHunk(i.len, num(i.anchor), num(i.focus), i.beyond, num(i.maxRows)) })),
    range_label: ROW_SETS.map((rows) => ({ in: rows, out: rangeLabel(rows) })),
    note_location: ROW_SETS.flatMap((rows, k) => [{ in: { path: PATHS[k % PATHS.length]!, rows }, out: noteLocation(PATHS[k % PATHS.length]!, rows) }]),
    first_line: ROW_SETS.map((rows) => {
      const n = firstLine(rows);
      return { in: rows, out: Number.isFinite(n) ? n : null };
    }),
    find_rows: FIND_INPUTS.map((i) => ({ in: i, out: findRows(i.files, i.path, i.rows) })),
    quote_row: QUOTE_INPUTS.map((row) => ({ in: row, out: quoteRow(row) })),
  };
}
