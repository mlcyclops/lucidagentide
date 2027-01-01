// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of tests/personal_ops_bun.rs: the real agent_kg.ts, distiller.ts, recall.ts and
// desktop/personal.ts. Made-up data, temporary folders.
// Usage: bun interop_personal_ops.ts <file>; the file holds a JSON list of operations, and one result per operation
// is printed. Text that may hold half a surrogate pair crosses as a JSON escape.

import { readFileSync } from "node:fs";
import * as personal from "../../../../desktop/personal.ts";
import { searchGraph, vetAgentWrite } from "../../../../harness/personal/agent_kg.ts";
import { EXTRACT_SYSTEM, heuristicExtractor, modelExtractor } from "../../../../harness/personal/distiller.ts";
import { escapeMarkdown } from "../../../../harness/export/safe_export.ts";
import { buildRecallFromGraph } from "../../../../harness/personal/recall.ts";
import type { PersonalGraph, PersonalScope, ScopeView } from "../../../../harness/personal/store.ts";

type Op = [name: string, ...args: unknown[]];
// The one writer of the list is personal_ops_bun.rs.
const ops = JSON.parse(readFileSync(process.argv[2]!, "utf8")) as Op[];

async function run([name, ...args]: Op): Promise<unknown> {
  const a = args as string[]; // the text arguments, which is most of them
  switch (name) {
    case "prompt": return EXTRACT_SYSTEM;
    case "vet": return vetAgentWrite(args[0], args[1] as Parameters<typeof vetAgentWrite>[1]);
    case "search": return searchGraph(args[0] as PersonalGraph, args[1] as Parameters<typeof searchGraph>[1]);
    case "heuristic": return heuristicExtractor({ user: a[0]!, assistant: "" });
    case "model": return await modelExtractor(async () => a[0]!)({ user: "x", assistant: "" });
    case "recall": {
      // The facts the combined view holds, as store.graph() and nonCui() filter them.
      const g = args[0] as PersonalGraph;
      return buildRecallFromGraph({ ...g, facts: g.facts.filter((f) => f.status === "active" && f.scope !== "cui") });
    }
    case "hidden": {
      // The code points escapeMarkdown writes out as their number, as [first, last] ranges.
      const ranges: [number, number][] = [];
      for (let c = 0; c <= 0x10ffff; c++) {
        if (c >= 0xd800 && c <= 0xdfff) continue;
        if (!escapeMarkdown(String.fromCodePoint(c)).startsWith("\\u{")) continue;
        const last = ranges.at(-1);
        if (last && last[1] === c - 1) last[1] = c;
        else ranges.push([c, c]);
      }
      return ranges;
    }
    case "enable": return void personal.enablePersonal(true);
    case "unlock": return personal.unlockPersonal(a[0]!);
    case "cuiUnlock": return personal.unlockCui(a[0]!);
    case "scope": return void personal.setScope(a[0] as ScopeView);
    case "graph": return personal.personalGraph();
    case "preamble": return personal.recallPreamble();
    case "agentRecall": return personal.agentRecall(args[0] as Parameters<typeof personal.agentRecall>[0]);
    case "retain": return personal.agentRetain(args[0]);
    case "forget": return personal.forgetFact(a[0]!);
    case "relate": return personal.relateEntities(a[0]!, a[1]!, a[2] ?? undefined);
    case "unrelate": return personal.unrelateEntities(a[0]!, a[1]!, a[2] ?? undefined);
    case "report": return personal.addReportToKg(a[0] as PersonalScope, a[1]!, a[2]!);
    case "exports": return personal.exportHistory();
    case "learn": return void (await personal.learnFromTurn(a[0]!, "I prefer an assistant's own words."));
    default: throw new Error(`unknown op ${name}`);
  }
}

const results: unknown[] = [];
for (const op of ops) {
  try { results.push((await run(op)) ?? null); } catch (e) { results.push({ error: (e as Error).message }); }
}
process.stdout.write(`${JSON.stringify(results)}\n`, () => process.exit(0));
