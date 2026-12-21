// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/lane_thread.ts - P-FLEET.PROMOTE1 (ADR-0830): the pure rules behind a promoted lane's thread in the
// main composer. DOM-free and tested (lane_thread.test.ts); app.ts only draws what these return.
//
//   1. A watched tool event either SETTLES the chip its call opened or DRAWS a chip. A call can reach the composer
//      already finished: the engine emits its first and only event as done/failed when the tool_call arrives
//      terminal, and a call opened between the promote() snapshot and the watch attaching is first seen at its
//      settle. Both are drawn, already settled, so the watched view shows every call the seeded view does.
//   2. A transcript record as the thread draws it. Records carry their tool calls, which draw as chips; an older
//      persisted record has only the engine's leading `[ran: ...]` lines, which fold into ONE summary chip instead
//      of showing as raw prose.

import { seedText, type SeedRecord, type SeedTool } from "./fleet_dock_model.ts";
import { humanMs } from "../turn_progress.ts";
import type { LaneEvent } from "./bridge.ts";

export type LaneToolEvent = Extract<LaneEvent, { type: "tool" }>;

/** What a watched tool event does to the thread. */
export type LaneToolStep =
  | { kind: "settle"; id: string; ok: boolean; elapsedMs?: number }
  | { kind: "draw"; tool: SeedTool };

/** Settle the open chip for this call when there is one; otherwise draw the call, already settled when the event is
 *  terminal (failed look, run length), with every field the event carries. `isOpen` says whether the thread holds
 *  an open chip for a call id. */
export function laneToolStep(e: LaneToolEvent, isOpen: (id: string) => boolean): LaneToolStep {
  const terminal = e.status === "done" || e.status === "failed";
  if (e.id && terminal && isOpen(e.id)) {
    return { kind: "settle", id: e.id, ok: e.status === "done", ...(e.elapsedMs !== undefined ? { elapsedMs: e.elapsedMs } : {}) };
  }
  const tool: SeedTool = { name: e.name, detail: e.detail };
  if (e.id) tool.id = e.id;
  if (e.code) tool.code = e.code;
  if (e.input) tool.input = e.input;
  if (e.intent) tool.intent = e.intent;
  if (terminal) tool.ok = e.status !== "failed";
  if (terminal && e.elapsedMs !== undefined) tool.elapsedMs = e.elapsedMs;
  return { kind: "draw", tool };
}

/** The drilldown's tool line: the tool word and, once the call settled, how long it ran or how long until it
 *  failed. Written on first open and rewritten when the call settles with the panel already filled. */
export function chipToolLine(k: string, failed: boolean, elapsedMs?: number): string {
  return `Tool: ${k}${elapsedMs !== undefined ? ` \u00b7 ${failed ? "failed after" : "took"} ${humanMs(elapsedMs)}` : ""}`;
}

/** One leading bookkeeping line: `[ran: <title>]` per call (fleet_lanes.ts #foldLiveTurn), or the folded
 *  `[ran N tool calls: a, b]` note an older composer seed wrote. */
const RAN_TITLE = /^\[ran: ?(.*)\]$/;
const RAN_NOTE = /^\[ran (\d+) tool calls?(?:: (.*?))?(?:, \+\d+ more)?\]$/;

/** A transcript record as the thread draws it: the answer text, and the tool calls as chips. A record with tool
 *  records draws those (seedText already dropped the `[ran: ...]` lines that stood for them). A record without
 *  them (an older persisted transcript) has only the leading `[ran ...]` lines; they fold into ONE chip that
 *  counts the calls and lists their titles in its drilldown, so no raw `[ran` line reaches the thread. */
export function laneRecordView(r: SeedRecord): { text: string; tools: SeedTool[] } {
  const text = seedText(r);
  if (r.role !== "assistant") return { text, tools: [] };
  if (r.tools?.length) return { text, tools: r.tools };
  const lines = text.split("\n");
  const titles: string[] = [];
  let calls = 0;
  let n = 0;
  for (; n < lines.length; n++) {
    const line = lines[n]!.trim();
    const title = RAN_TITLE.exec(line);
    if (title) { calls++; if (title[1]!.trim()) titles.push(title[1]!.trim()); continue; }
    const note = RAN_NOTE.exec(line);
    if (note) { calls += Number(note[1]); if (note[2]) titles.push(...note[2].split(", ").filter(Boolean)); continue; }
    break;
  }
  if (!calls) return { text, tools: [] };
  const names = [...new Set(titles)];
  const summary: SeedTool = { name: "tool", detail: `ran ${calls} tool call${calls === 1 ? "" : "s"}${names.length ? `: ${names.join(", ")}` : ""}` };
  if (titles.length) summary.input = titles.join("\n");
  return { text: lines.slice(n).join("\n").trim(), tools: [summary] };
}
