// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/lane_thread.test.ts - P-FLEET.PROMOTE1 (ADR-0830): a promoted lane's watched view draws every
// call a re-promote would (including calls that arrive already finished), settles open chips in place, and folds an
// older transcript's `[ran ...]` lines into one chip.

import { describe, expect, test } from "bun:test";
import { chipToolLine, laneRecordView, laneToolStep, type LaneToolEvent } from "./lane_thread.ts";
import type { SeedTool } from "./fleet_dock_model.ts";

/** The watched bubble as app.ts keeps it: chips by call id, in draw order. */
function watch(events: LaneToolEvent[], snapshot: SeedTool[] = []): SeedTool[] {
  const drawn: SeedTool[] = snapshot.map((t) => ({ ...t }));
  const byId = new Map(drawn.filter((t) => t.id).map((t) => [t.id!, t]));
  for (const e of events) {
    const step = laneToolStep(e, (id) => byId.has(id));
    if (step.kind === "settle") {
      const c = byId.get(step.id)!;
      c.ok = step.ok;
      if (step.elapsedMs !== undefined) c.elapsedMs = step.elapsedMs;
      continue;
    }
    drawn.push(step.tool);
    if (step.tool.id) byId.set(step.tool.id, step.tool);
  }
  return drawn;
}

describe("laneToolStep", () => {
  test("a call that opens and then settles is one chip, settled in place", () => {
    const drawn = watch([
      { type: "tool", id: "c1", status: "open", name: "execute", detail: "git log", input: "git log --oneline" },
      { type: "tool", id: "c1", status: "done", name: "execute", detail: "git log", elapsedMs: 2000 },
    ]);
    expect(drawn).toEqual([{ id: "c1", name: "execute", detail: "git log", input: "git log --oneline", ok: true, elapsedMs: 2000 }]);
  });

  test("an open chip that fails takes the failed look", () => {
    const drawn = watch([
      { type: "tool", id: "c1", status: "open", name: "execute", detail: "bun test" },
      { type: "tool", id: "c1", status: "failed", name: "execute", detail: "bun test", elapsedMs: 4000 },
    ]);
    expect(drawn).toHaveLength(1);
    expect(drawn[0]).toMatchObject({ ok: false, elapsedMs: 4000 });
  });

  test("a call that arrives already done is drawn, settled, with its code, input and intent", () => {
    const e: LaneToolEvent = {
      type: "tool", id: "c2", status: "done", name: "edit", detail: "src/a.ts",
      code: { path: "src/a.ts", oldText: "a", newText: "b" }, intent: "Renaming the helper",
    };
    expect(watch([e])).toEqual([{ id: "c2", name: "edit", detail: "src/a.ts", code: { path: "src/a.ts", oldText: "a", newText: "b" }, intent: "Renaming the helper", ok: true }]);
  });

  test("a call that arrives already failed is drawn with the failed look", () => {
    const drawn = watch([{ type: "tool", id: "c3", status: "failed", name: "execute", detail: "rm -rf build", input: "rm -rf build" }]);
    expect(drawn).toEqual([{ id: "c3", name: "execute", detail: "rm -rf build", input: "rm -rf build", ok: false }]);
  });

  test("a settle for a call opened after the promote snapshot is drawn settled, and the snapshot's own call settles in place", () => {
    const snapshot: SeedTool[] = [{ id: "s1", name: "read", detail: "README.md" }];
    const drawn = watch([
      { type: "tool", id: "s1", status: "done", name: "read", detail: "README.md", elapsedMs: 1000 },
      { type: "tool", id: "late", status: "done", name: "execute", detail: "ls", elapsedMs: 3000 },
    ], snapshot);
    expect(drawn).toEqual([
      { id: "s1", name: "read", detail: "README.md", ok: true, elapsedMs: 1000 },
      { id: "late", name: "execute", detail: "ls", ok: true, elapsedMs: 3000 },
    ]);
  });

  test("the watched chip carries what the engine records for a call that arrived terminal (live and re-promote agree)", () => {
    // fleet_lanes.ts records an arrive-terminal call as { name, detail, id, input, intent, ok } and emits the same fields.
    const record: SeedTool = { name: "execute", detail: "make build", id: "c9", input: "make build", intent: "Building", ok: true };
    const drawn = watch([{ type: "tool", id: "c9", status: "done", name: "execute", detail: "make build", input: "make build", intent: "Building" }]);
    expect(drawn).toEqual([record]);
  });

  test("an event without a call id always draws, unsettled", () => {
    expect(laneToolStep({ type: "tool", name: "read", detail: "a.md" }, () => true)).toEqual({ kind: "draw", tool: { name: "read", detail: "a.md" } });
  });
});

describe("chipToolLine", () => {
  test("the drilldown's tool line reads open, done and failed", () => {
    expect(chipToolLine("execute", false)).toBe("Tool: execute");
    expect(chipToolLine("execute", false, 2000)).toBe("Tool: execute \u00b7 took 2 s");
    expect(chipToolLine("execute", true, 61_000)).toBe("Tool: execute \u00b7 failed after 1 m 1 s");
  });
});

describe("laneRecordView", () => {
  test("a record with tool records draws them as chips and drops the [ran: ...] lines from the text", () => {
    const tools: SeedTool[] = [{ name: "execute", detail: "bun test" }, { name: "read", detail: "a.ts" }];
    expect(laneRecordView({ role: "assistant", text: "[ran: bun test]\n[ran: a.ts]\nAll green.", tools })).toEqual({ text: "All green.", tools });
  });

  test("an older record without tool records folds its [ran: ...] lines into one chip, prose kept verbatim", () => {
    const v = laneRecordView({ role: "assistant", text: "[ran: bash]\n[ran: read]\n[ran: bash]\nAll 194 tests pass.\n\nNothing to fix." });
    expect(v.text).toBe("All 194 tests pass.\n\nNothing to fix.");
    expect(v.tools).toEqual([{ name: "tool", detail: "ran 3 tool calls: bash, read", input: "bash\nread\nbash" }]);
  });

  test("the folded [ran N tool calls: ...] note an older seed wrote folds the same way", () => {
    const v = laneRecordView({ role: "assistant", text: "[ran 4 tool calls: bash, read, +2 more]\nDone." });
    expect(v.text).toBe("Done.");
    expect(v.tools).toEqual([{ name: "tool", detail: "ran 4 tool calls: bash, read", input: "bash\nread" }]);
  });

  test("a record that is only [ran: ...] lines leaves no text and one chip", () => {
    expect(laneRecordView({ role: "assistant", text: "[ran: bash]" })).toEqual({ text: "", tools: [{ name: "tool", detail: "ran 1 tool call: bash", input: "bash" }] });
    // a call whose title was empty is counted, and no title is invented for it
    expect(laneRecordView({ role: "assistant", text: "[ran: ]" })).toEqual({ text: "", tools: [{ name: "tool", detail: "ran 1 tool call" }] });
  });

  test("a [ran: ...] line inside the answer is prose, and a user turn is never rewritten", () => {
    const prose = "The engine writes lines like\n[ran: bash]\nbefore the answer.";
    expect(laneRecordView({ role: "assistant", text: prose })).toEqual({ text: prose, tools: [] });
    expect(laneRecordView({ role: "user", text: "[ran: read]\nwhat did that do?" })).toEqual({ text: "[ran: read]\nwhat did that do?", tools: [] });
  });
});
