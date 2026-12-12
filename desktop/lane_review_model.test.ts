// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-DIFFNOTE.1 (ADR-0782): the pure half of Review changes. The diff parser decides which line number a note
// quotes, so it is pinned on every row kind; the selection rule decides what a drag can cover, so its limits
// (one hunk, NOTE_MAX_ROWS rows, the anchor kept) are pinned edge by edge.

import { describe, expect, test } from "bun:test";
import {
  addedFileDiff, findRows, firstLine, NOTE_MAX_ROWS, noteLocation, parseUnifiedDiff, QUOTE_LINE_MAX, quoteRow, rangeLabel, selectInHunk, unquoteGitPath,
} from "./lane_review_model.ts";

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

describe("parseUnifiedDiff", () => {
  const files = parseUnifiedDiff(DIFF);

  test("every file, its status and its path (a path with a space too)", () => {
    expect(files.map((f) => [f.path, f.status])).toEqual([
      ["src/app.ts", "modified"], ["docs/new file.md", "added"], ["old.txt", "deleted"], ["logo.png", "modified"],
    ]);
    expect(files[3]!.hunks).toEqual([]);
    expect(files[3]!.note).toBe("Binary file, not shown.");
  });

  test("each row carries its base and worktree line numbers by kind", () => {
    const [h1, h2] = files[0]!.hunks;
    expect(h1!.rows).toEqual([
      { kind: "ctx", old: 1, new: 1, text: "import x from 'x';" },
      { kind: "del", old: 2, new: null, text: "const a = 1;" },
      { kind: "add", old: null, new: 2, text: "const a = 2;" },
      { kind: "add", old: null, new: 3, text: "const b = 3;" },
      { kind: "ctx", old: 3, new: 4, text: "export { a };" },
      { kind: "ctx", old: 4, new: 5, text: "// end" },
    ]);
    expect(h2!.header).toBe("@@ -20,2 +21,2 @@ function tail() {");
    // "\ No newline at end of file" is not a row
    expect(h2!.rows.map((r) => [r.kind, r.old, r.new])).toEqual([["del", 20, null], ["add", null, 21], ["ctx", 21, 22]]);
  });

  test("an added line that looks like a --- header stays a row", () => {
    expect(files[1]!.hunks[0]!.rows.map((r) => r.text)).toEqual(["# Title", "--- a horizontal rule, not a header"]);
    expect(files[1]!.path).toBe("docs/new file.md");
  });

  test("a file past the row cap stops there and says so", () => {
    const big = ["diff --git a/b.txt b/b.txt", "--- a/b.txt", "+++ b/b.txt", "@@ -0,0 +1,5 @@", "+1", "+2", "+3", "+4", "+5"].join("\n");
    const [f] = parseUnifiedDiff(big, 3);
    expect(f!.hunks[0]!.rows.map((r) => r.text)).toEqual(["1", "2", "3"]);
    expect(f!.note).toContain("first 3 lines");
  });

  test("git's quoted paths are unquoted (octal UTF-8 and escapes)", () => {
    expect(unquoteGitPath("\"a/caf\\303\\251 \\\"x\\\".ts\"")).toBe("a/café \"x\".ts");
    expect(unquoteGitPath("plain/path.ts")).toBe("plain/path.ts");
    const q = ["diff --git \"a/tab\\there.ts\" \"b/tab\\there.ts\"", "--- \"a/tab\\there.ts\"", "+++ \"b/tab\\there.ts\"", "@@ -1 +1 @@", "-x", "+y"].join("\n");
    expect(parseUnifiedDiff(q)[0]!.path).toBe("tab\there.ts");
  });
});

describe("addedFileDiff", () => {
  test("an untracked file is one all-added hunk numbered from 1, CRLF folded", () => {
    const f = addedFileDiff("notes/todo.md", "one\r\ntwo\n");
    expect(f.status).toBe("untracked");
    expect(f.hunks[0]!.header).toBe("@@ -0,0 +1,2 @@");
    expect(f.hunks[0]!.rows).toEqual([{ kind: "add", old: null, new: 1, text: "one" }, { kind: "add", old: null, new: 2, text: "two" }]);
    expect(addedFileDiff("e", "").note).toBe("Empty file.");
    expect(addedFileDiff("big", "a\nb\nc\n", 2).note).toContain("first 2 lines");
  });
});

describe("selectInHunk: a note's range never leaves its hunk", () => {
  test("a drag selects anchor to focus in either direction", () => {
    expect(selectInHunk(10, 2, 5)).toEqual({ from: 2, to: 5 });
    expect(selectInHunk(10, 5, 2)).toEqual({ from: 2, to: 5 });
    expect(selectInHunk(10, 4, 4)).toEqual({ from: 4, to: 4 });
  });

  test("a focus past the hunk's end or before its start pins to that edge", () => {
    expect(selectInHunk(6, 2, 0, 1)).toEqual({ from: 2, to: 5 });
    expect(selectInHunk(6, 3, 5, -1)).toEqual({ from: 0, to: 3 });
  });

  test("out-of-range and junk indices are clamped into the hunk", () => {
    expect(selectInHunk(4, -3, 99)).toEqual({ from: 0, to: 3 });
    expect(selectInHunk(4, Number.NaN, 1)).toEqual({ from: 0, to: 1 });
    expect(selectInHunk(0, 0, 0)).toEqual({ from: 0, to: -1 });
  });

  test("the range is capped at NOTE_MAX_ROWS, keeping the anchor and giving up the far end", () => {
    const len = NOTE_MAX_ROWS * 3;
    expect(selectInHunk(len, 10, len - 1)).toEqual({ from: 10, to: 10 + NOTE_MAX_ROWS - 1 });
    expect(selectInHunk(len, len - 1, 0)).toEqual({ from: len - NOTE_MAX_ROWS, to: len - 1 });
    expect(selectInHunk(len, 5, 0, 1, 4)).toEqual({ from: 5, to: 8 });
  });
});

describe("how a note names its lines", () => {
  const rows = parseUnifiedDiff(DIFF)[0]!.hunks[0]!.rows;
  test("the worktree side when any row is still in the file; base numbers only for removed-only ranges", () => {
    expect(rangeLabel(rows.slice(1, 4))).toBe("lines 2-3");
    expect(rangeLabel(rows.slice(2, 3))).toBe("line 2");
    expect(rangeLabel(rows.slice(1, 2))).toBe("removed line 2");
    expect(noteLocation("src/app.ts", rows.slice(1, 5))).toBe("src/app.ts:2-4");
    expect(noteLocation("src/app.ts", rows.slice(4, 5))).toBe("src/app.ts:4");
    expect(noteLocation("src/app.ts", rows.slice(1, 2))).toBe("src/app.ts (removed 2)");
    expect(firstLine(rows.slice(1, 4))).toBe(2);
  });

  test("a quoted row is marker, line number, text; a long line is clipped and says so", () => {
    expect(quoteRow(rows[1]!)).toBe("- 2 | const a = 1;");
    expect(quoteRow(rows[2]!)).toBe("+ 2 | const a = 2;");
    expect(quoteRow(rows[0]!)).toBe("  1 | import x from 'x';");
    const long = quoteRow({ kind: "add", old: null, new: 9, text: "x".repeat(QUOTE_LINE_MAX + 50) });
    expect(long.startsWith(`+ 9 | ${"x".repeat(QUOTE_LINE_MAX)} [line clipped`)).toBe(true);
  });
});

describe("findRows: a note re-found after a reload", () => {
  const files = parseUnifiedDiff(DIFF);
  test("the same rows in the same file are found where they now sit", () => {
    const rows = files[0]!.hunks[1]!.rows.slice(0, 2);
    expect(findRows(files, "src/app.ts", rows)).toEqual({ file: 0, hunk: 1, from: 0, to: 1 });
  });
  test("changed text, another file or no rows finds nothing", () => {
    const rows = files[0]!.hunks[1]!.rows.slice(0, 2).map((r) => ({ ...r, text: `${r.text}!` }));
    expect(findRows(files, "src/app.ts", rows)).toBeNull();
    expect(findRows(files, "other.ts", files[0]!.hunks[1]!.rows.slice(0, 1))).toBeNull();
    expect(findRows(files, "src/app.ts", [])).toBeNull();
  });
});
