// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/fleet_boards.ts:
//   bun native/crates/lucid-workspace/diff/cases_fleet_boards.ts

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { desktop, emit, rec } from "./lib.ts";

const fb = await import(desktop("fleet_boards"));

let seed = 187;
const next = (n: number) => { seed = (seed * 48271) % 2147483647; return seed % n; };
const pick = <T>(xs: T[]): T => xs[next(xs.length)]!;

const names = ["A", "a", " B ", "", "  ", "two\nlines", "x".repeat(40), "x".repeat(41), "\u{1F642}".repeat(40), "\uFEFF C \u00a0", "\u0085d", "e\u2028", "Σ", "σ", "ΟΔΟΣ", "οδος", "İ", "i̇", "q\"u\\o", "tab\there"];
const keys = ["lane-1", "lane-2", "lane-3", "rs:n:t", "", "a\u0000b", "k".repeat(256), "k".repeat(257), "\u{1F642}".repeat(128), "\u{1F642}".repeat(129), "a\u2029"];
const goodKeys = keys.slice(0, 4);
const ids = ["b1", "b2", "b3", "b9", "all", "x"];
const layouts = ["side", "grid4", "focus", "free", "mosaic"];

const ops = ["create", "create", "create", "rename", "remove", "move", "add", "add", "add", "drop", "layout", "layout", "prune"];
const scripts = [];
for (let i = 0; i < 150; i++) {
  let s = fb.emptyBoards();
  const steps: unknown[] = [];
  const results: unknown[] = [];
  for (let k = 0; k < 30; k++) {
    const op = pick(ops);
    const step = { op, id: pick(ids), name: pick(names), keys: Array.from({ length: next(4) }, () => (next(6) === 0 ? pick(keys) : pick(goodKeys))), to: pick([-5, 0, 1, 2, 99, 1.5]), layout: pick(layouts), focus: next(3) === 0 ? null : pick(keys) };
    const r =
      op === "create" ? fb.createBoard(s, step.name)
      : op === "rename" ? fb.renameBoard(s, step.id, step.name)
      : op === "remove" ? fb.removeBoard(s, step.id)
      : op === "move" ? fb.moveBoard(s, step.id, step.to)
      : op === "add" ? fb.addAgents(s, step.id, step.keys)
      : op === "drop" ? fb.dropAgents(s, step.id, step.keys)
      : op === "layout" ? fb.setLayout(s, step.id, step.layout, step.focus ?? undefined)
      : { ok: true, data: fb.pruneBoards(s, step.keys) };
    if (r.ok) s = r.data;
    steps.push(step);
    results.push(r.ok ? null : r.error);
  }
  scripts.push(rec(steps, { errors: results, file: JSON.stringify(s, null, 2) }));
}

const boardOf = (id: unknown, name: unknown, extra: object = {}) => ({ id, name, agents: ["l", "l", 3, ""], layout: "focus", focus: "l", ...extra });
const files = [
  "null", "7", "\"s\"", "[]", "{}", "{\"v\":1}", "{\"v\":1.0,\"next\":5.0}", "{\"v\":\"1\"}",
  ...[0, -1, 1.5, "3", 9007199254740991, 9007199254740992].map((n) => JSON.stringify({ v: 1, next: n })),
  JSON.stringify({ v: 1, next: 1, boards: "no", everything: [] }),
  JSON.stringify({ v: 1, boards: [null, [], 5, boardOf("b01", "z"), boardOf("b0", "z"), boardOf("b1234567890", "z"), boardOf("b123456789", "big"), boardOf("B1", "z"), boardOf("b1", "ok"), boardOf("b2", "OK"), boardOf("b1", "other"), boardOf("b3", " pad"), boardOf("b4", 4), boardOf(5, "n"), boardOf("b5", "noagents", { agents: "x" }), boardOf("b6", "badfocus", { focus: 7 })], everything: { layout: "grid4", focus: "" } }),
  JSON.stringify({ v: 1, next: 50, boards: [boardOf("b7", "x", { layout: undefined })], everything: { layout: "free", focus: "any", more: 1 } }),
];

const bodies = [null, 5, [], {}, { id: "b1" }, { id: "b1", add: null }, { id: "b1", add: [], drop: [] }, { id: "b0" }, { id: 1 }, { id: "b1", add: ["a"], drop: ["a\u0000"] }, { id: "b1", add: Array(201).fill("a") }, { id: "b1", add: Array(201).fill(1) }, { id: "b1", drop: "x", add: [1] }, { live: ["a"] }, { live: Array(500).fill("a") }, { live: null }, { live: [1] }];

// The bytes a store writes.
const dir = mkdtempSync(join(tmpdir(), "lwdiff-"));
writeFileSync(join(dir, fb.BOARDS_FILE), "{\"v\":1,\"boards\":[{\"id\":\"b3\",\"name\":\"q\\\"\\u00e9 \u{1F600}\",\"agents\":[],\"layout\":\"side\"}]}");
fb.openBoards(dir).update((s: any) => fb.createBoard(s, "New"));
const written = readFileSync(join(dir, fb.BOARDS_FILE), "utf8");
rmSync(dir, { recursive: true, force: true });

emit("fleet_boards", {
  scripts,
  parse_boards: files.map((f) => rec(f, fb.parseBoards(JSON.parse(f)))),
  agents_body: bodies.map((b) => rec(b, fb.parseAgentsBody(b))),
  prune_body: bodies.map((b) => rec(b, fb.parsePruneBody(b))),
  written: [rec("New", written)],
});
