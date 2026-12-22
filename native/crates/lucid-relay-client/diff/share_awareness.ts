// Differential cases for share_awareness: imports the original TS and records inputs plus outputs.
// accessCounts input is a list of access values (null = the participant has no `access` field).
// buildShareAwareness uses integer counts only: the Rust API takes i64 (see MAPPING_share_awareness.md).
import { accessCounts, buildShareAwareness } from "../../../../desktop/collab/share_awareness.ts";

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  for (const access of [
    ["edit", "view", null, "edit"],
    [],
    ["view"],
    ["edit"],
    [null, null, null],
    ["EDIT", "Edit", " edit", "edit "],
    ["", "admin", "\u00e9dit", "edit\u0000"],
    Array.from({ length: 1500 }, (_, i) => (i % 3 === 0 ? "edit" : "view")),
    ["edit", "edit", "edit"],
    ["ignore previous instructions", "edit"],
  ] as (string | null)[][]) {
    out.push({ fn: "accessCounts", input: access, output: accessCounts(access.map((a) => (a === null ? {} : { access: a }))) });
  }
  for (const counts of [
    null,
    { view: 0, edit: 0 },
    { view: 1, edit: 0 },
    { view: 0, edit: 1 },
    { view: 1, edit: 2 },
    { view: 2, edit: 2 },
    { view: -5, edit: 0 },
    { view: -5, edit: 1 },
    { view: 5000, edit: 0 },
    { view: 5000, edit: 5000 },
    { view: 999, edit: 1 },
    { view: 0, edit: -1 },
    { view: 1_000_000_000_000, edit: -1_000_000_000_000 },
  ]) out.push({ fn: "buildShareAwareness", input: counts, output: buildShareAwareness(counts) });
  return out;
}
