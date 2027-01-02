// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/goal_dial.ts - P-GOAL.DIAL2 (ADR-0866): the rows of the /goal dial, for the engine and the setup sheet alike.
// PURE and import-free, so the renderer can bundle it.

export type DialRow = "shell" | "edit" | "delete" | "web-fetch" | "web-search" | "subagent";
type Tier = "T0" | "T1" | "T2" | "T3" | "T4";

/** The tier of every call of a row. A shell command has its own tier (the command classifier). */
export const ROW_TIER: Readonly<Record<Exclude<DialRow, "shell">, Tier>> = {
  edit: "T1", delete: "T3", "web-fetch": "T2", "web-search": "T2", subagent: "T2",
};

/** Where a row stands until the user moves it: a loop can write, look things up and delegate, which is what it is for.
 *  Commands that change something, and deleting, wait for the user to turn them on. */
export const DIAL_DEFAULT: Readonly<Record<DialRow, Tier>> = {
  shell: "T0", edit: "T1", delete: "T0", "web-fetch": "T2", "web-search": "T2", subagent: "T2",
};

const ROW_OF_TOOL: Readonly<Record<string, DialRow>> = {
  write: "edit", edit: "edit", ast_edit: "edit", lsp: "edit", move: "edit", delete: "delete", task: "subagent",
  web_search: "web-search", browser: "web-fetch", browser_open: "web-fetch", web: "web-fetch", fetch: "web-fetch",
};

/** omp's ways to write "remove this file" in an edit: `op` of a patch, a line of apply_patch, a line of a hashline edit.
 *  LUCID sets the `replace` form, which has none; a user may set another one for a model. */
const DELETE_LINE = /^(?:\*\*\* Delete File: .+|REM)\s*$/m;
const deletes = (v: unknown): boolean => !!v && typeof v === "object" && (("op" in v && v.op === "delete")
  || ("edits" in v && Array.isArray(v.edits) && v.edits.some(deletes)) || ("input" in v && typeof v.input === "string" && DELETE_LINE.test(v.input)));

/** The row a tool call falls under, or null when none covers it (reading, a tool of an MCP server). An edit that removes
 *  a file is a delete: `title` is omp's name for the request, `input` what the tool runs with. */
export function dialRow(tool: string, title = "", input?: unknown): DialRow | null {
  const row = Object.hasOwn(ROW_OF_TOOL, tool) ? ROW_OF_TOOL[tool]! : null;
  return row === "edit" && (/^Delete /.test(title) || deletes(input)) ? "delete" : row;
}
