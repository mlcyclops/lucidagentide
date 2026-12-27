// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: the tables of one or more result files of measure.ts. With several files of one app the middle
// run counts for the time to open and the frames.
//
//   bun table.ts <result.json>...

import { readFileSync } from "node:fs";

interface Use { mb: number; gpuMb: number | null }
interface Stats { fps: number; p99: number; max: number }
interface Row {
  kind: string; error?: string; openMs: number | null; before: Use; open: Use; after: Use; end: Use; cpuPercent: number | null;
  frames: { page: Stats; frame: Stats | null };
  cycles: { openMs: number | null; closedMb: number; processes: number }[];
}

const files = process.argv.slice(2).map((f) => JSON.parse(readFileSync(f, "utf8")) as { target: string; platform: string; results: Row[] });
const middle = (v: number[]): number => [...v].sort((a, b) => a - b)[v.length >> 1]!;
const n = (v: number | null | undefined, digits = 0): string => (v === null || v === undefined || !Number.isFinite(v) ? "-" : v.toFixed(digits));
const kinds = [...new Set(files.flatMap((f) => f.results.map((r) => r.kind)))];

console.log("| page | app | open (ms) | open again (ms) | frames/s | 1 % slowest over (ms) | slowest (ms) | processor (%) | memory before / open / 30 s after (MB) | graphics memory (MB) | after all cycles (MB) |");
console.log("|---|---|---|---|---|---|---|---|---|---|---|");
for (const kind of kinds) {
  for (const target of new Set(files.map((f) => f.target))) {
    const all = files.filter((f) => f.target === target).flatMap((f) => f.results).filter((r) => r.kind === kind);
    if (!all.length) continue;
    const runs = all.filter((r) => !r.error);
    if (!runs.length) { console.log(`| ${kind} | ${target} | failed: ${all[0]!.error} |`); continue; }
    // A framed page is measured in its frame.
    const seen = runs.map((r) => r.frames.frame ?? r.frames.page), mem = runs.find((r) => r.cycles.length) ?? runs[0]!;
    const opens = runs.map((r) => r.openMs).filter((v) => v !== null), again = mem.cycles.map((c) => c.openMs).filter((v) => v !== null);
    const use = (key: (u: Use) => number | null): string => [mem.before, mem.open, mem.after].map((u) => n(key(u))).join(" / ");
    console.log(`| ${kind} | ${target} | ${n(middle(opens))} | ${n(middle(again))} | ${n(middle(seen.map((s) => s.fps)), 1)} | ${n(middle(seen.map((s) => s.p99)))} | ${n(middle(seen.map((s) => s.max)))} | ${n(middle(runs.map((r) => r.cpuPercent ?? NaN)))} | ${use((u) => u.mb)} | ${use((u) => u.gpuMb)} | ${mem.cycles.length ? n(mem.end.mb) : "-"} |`);
  }
}
console.log("\nMemory (MB) 3 s after each close:\n");
for (const f of files) for (const r of f.results) if (r.cycles?.length) console.log(`- ${r.kind}, ${f.target}: ${r.cycles.map((c) => c.closedMb).join(" ")}`);
