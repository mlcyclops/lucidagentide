// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden cases for the Rust fleet model (native/crates/lucid-ui/src/areas/fleet/model). Runs the TS pure functions
// and writes golden.tsv next to this file: one case per line, tab-separated fn, expected, args..., with backslash,
// tab, newline and carriage return escaped. Regenerate: bun native/fixtures/lucid-ui/fleet/gen.ts

import { boardNameProblem } from "../../../../desktop/renderer/fleet_boards_view.ts";
import { ranTitle, seedText, turnKey } from "../../../../desktop/renderer/fleet_dock_model.ts";
import { assignLane, createGroup, loadGroups, saveGroups, toggleCollapsed } from "../../../../desktop/renderer/lane_groups.ts";
import { acceptLaneImage, stagedChip } from "../../../../desktop/renderer/lane_view_model.ts";
import type { BoardsView } from "../../../../desktop/renderer/bridge.ts";

const esc = (s: string): string => s.replace(/\\/g, "\\\\").replace(/\t/g, "\\t").replace(/\n/g, "\\n").replace(/\r/g, "\\r");
const rows: string[] = [];
const row = (f: string, expected: string, ...args: string[]): void => { rows.push([f, expected, ...args].map(esc).join("\t")); };

for (const [role, text] of [
  ["user", "  hello   world  "], ["user", "look\n[attached 1 image]"], ["user", "look\n[attached 12 images]"],
  ["user", "drained [3 files]"], ["user", "drained [1 image, 1 file]"], ["user", "drained [x images]"],
  ["user", "cut\u2026"], ["user", "cut\u2026[truncated]"], ["user", "\u00e9".repeat(130)], ["user", "a\u{1F600}".repeat(50)],
  ["assistant", "[ran: a]\nbody\n[ran: b]\ntail"], ["assistant", "x\n[turn ended in error: a]b]"], ["assistant", "[turn ended in error: ]"],
  ["assistant", "pre [turn ended in error: z]"], ["assistant", "\u00a0\ufeff"], ["user", "tabs\tand\r\nnewlines"],
] as const) row("turnKey", turnKey(role, text) ?? "<none>", role, text);

for (const t of ["  a\n\tb  ", "x".repeat(170), "\u{1F600}".repeat(90), "plain"]) row("ranTitle", ranTitle(t), t);

const seedCases: [ "user" | "assistant", string, string, string[]][] = [
  ["assistant", "[ran: ls]\n[ran: cat a\nb]\nprose\n[turn ended in error: e]", "e", ["ls", "cat a\nb"]],
  ["assistant", "[ran: ls]\n[ran: cat a\nb]", "", ["ls", "cat a\nb"]],
  ["assistant", "[ran: other]\nprose", "", ["ls"]],
  ["assistant", "  spaced  \n[turn ended in error: e]", "", []],
  ["user", "  user text  ", "", ["ls"]],
];
for (const [role, text, error, details] of seedCases) {
  row("seedText", seedText({ role, text, ...(error ? { error } : {}), tools: details.map((d) => ({ name: "t", detail: d })) }), role, text, error, ...details);
}

const v: BoardsView = { v: 1, next: 3, boards: [{ id: "b1", name: "Fixes", agents: [], layout: "side" }, { id: "b2", name: "\u00c9t\u00c9", agents: [], layout: "side" }], everything: { layout: "side" } };
for (const n of ["", " \t ", "ok", "\u00e9t\u00e9", "FIXES", "a\u0001b", "a\u0085b", "x".repeat(40), "\u{1F600}".repeat(40), "\u{1F600}".repeat(41)]) {
  row("boardNameProblem", boardNameProblem(v, n) ?? "<none>", n);
}

for (const n of ["  api   team ", "   ", "y".repeat(50), "\u{1F600}".repeat(25)]) row("createGroup", createGroup(loadGroups(null), n).name ?? "<none>", n);
let g = loadGroups(null);
g = createGroup(g, "backend").next; g = createGroup(g, "docs").next;
g = assignLane(g, "a", "backend"); g = assignLane(g, "c", "backend"); g = assignLane(g, "d", "docs");
row("saveSeeded", saveGroups(toggleCollapsed(g, "backend")));
for (const [name, lane] of [["q\"uote\\back", "l\u0001\u0008"], ["tab\tname", "lane\u001f"]] as const) {
  const g1 = createGroup(loadGroups(null), name);
  row("saveEscapes", saveGroups(assignLane(g1.next, lane, g1.name)), name, lane);
}

for (const u of ["data:image/png;base64,AAAA", " DATA:IMAGE/JPG;BASE64,AA== ", "data:image/webp;base64,A=", "data:image/gif;base64,", "data:image/png;base64,AA AA", "data:image/pngx;base64,AA"]) {
  const r = acceptLaneImage([], u);
  row("acceptLaneImage", r.ok ? `ok ${r.image.mimeType} ${r.image.data}` : `err ${r.reason}`, u);
}
for (const [t, f] of [["short", 0], ["x".repeat(140), 1], ["x".repeat(141), 0], ["\u{1F600}".repeat(71), 2]] as const) {
  const c = stagedChip(t, 1, f);
  row("stagedChip", `${c.text}|${c.files ?? ""}`, t, String(f));
}

await Bun.write(new URL("./golden.tsv", import.meta.url), `${rows.join("\n")}\n`);
console.log(`golden.tsv: ${rows.length} cases`);
