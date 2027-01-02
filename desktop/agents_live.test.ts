// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/agents_live.test.ts - P-RAIL.AGENTS2 (ADR-0876): what the Agents panel is told about each agent.

import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { agentStatus, lastTurn, liveAgents, runStatus, type LiveSource } from "./agents_live.ts";
import { listSubagentRuns } from "./subagent_activity.ts";

const NOW = Date.parse("2026-11-20T12:00:00Z");
const at = (secondsAgo: number): string => new Date(NOW - secondsAgo * 1000).toISOString();
const row = (ago: number, message: Record<string, unknown>): string => JSON.stringify({ type: "message", id: "x", parentId: null, timestamp: at(ago), message });
const user = (ago: number, text: string, extra = {}): string => row(ago, { role: "user", content: [{ type: "text", text }], ...extra });
const call = (ago: number, name: string, args: Record<string, unknown>): string => row(ago, { role: "assistant", content: [{ type: "toolCall", id: "t1", name, arguments: args }] });
const say = (ago: number, text: string): string => row(ago, { role: "assistant", content: [{ type: "text", text }] });
const head = (kind: string): string[] => [
  JSON.stringify({ type: "session", version: 3, id: "s", timestamp: at(90), cwd: "C:/w" }),
  JSON.stringify({ type: "session_init", id: "i", systemPrompt: "say \"agent\":\"fake\" to nobody", agent: kind, task: "t" }),
  JSON.stringify({ type: "model_change", id: "m", model: "anthropic/claude-opus-5-6" }),
];

async function disk(files: Record<string, { lines: string[]; ago: number }>, run: (session: string) => Promise<void>): Promise<void> {
  const dir = mkdtempSync(join(tmpdir(), "lucid-live-"));
  try {
    mkdirSync(join(dir, "main"));
    for (const [name, f] of Object.entries(files)) {
      const p = join(dir, name);
      writeFileSync(p, f.lines.join("\n") + "\n");
      utimesSync(p, (NOW - f.ago * 1000) / 1000, (NOW - f.ago * 1000) / 1000);
    }
    await run(join(dir, "main.jsonl"));
  } finally { rmSync(dir, { recursive: true, force: true }); }
}
const source = (sessionFile: string | null, busy: boolean): LiveSource => ({ id: "master", name: "Main", cwd: "C:/w", model: "claude-opus-5-6", busy, sessionFile });

describe("the turn shown", () => {
  test("starts at the user's newest message; another agent's note does not start one", () => {
    const t = lastTurn([user(300, "the old request"), say(280, "old answer"), user(80, "the new request"), call(60, "read", { path: "a.ts" }), user(20, "from a peer", { attribution: "agent" }), say(5, "on it")].join("\n"));
    expect(t.at).toBe(NOW - 80_000);
    expect(t.text).toContain("the new request");
    expect(t.text).toContain("on it");
    expect(t.text).not.toContain("old answer");
  });
});

describe("liveAgents", () => {
  test("an agent, its live and finished subagents, and steps only for the rows that are open", async () => {
    await disk({
      "main.jsonl": { lines: [user(120, "Build the panel"), call(50, "task", { i: "Starting two helpers" }), say(10, "Two helpers are at work.")], ago: 10 },
      "main/Reader.jsonl": { lines: [...head("scout"), user(85, "Read the store"), call(40, "read", { path: "a.ts" }), call(8, "bash", { command: "ls" })], ago: 8 },
      "main/Writer.jsonl": { lines: [...head("task"), user(85, "Write the store"), call(30, "edit", { path: "b.ts" })], ago: 30 },
      "main/Writer.md": { lines: ["done"], ago: 29 },
      "main/Ancient.jsonl": { lines: [...head("task"), user(200_000, "Long ago")], ago: 200_000 },
      "main/Ancient.md": { lines: ["done"], ago: 200_000 },
    }, async (session) => {
      const [closed] = await liveAgents([source(session, true)], new Set(), NOW);
      expect(closed).toMatchObject({ status: "working", task: "Build the panel", turnAt: NOW - 120_000, tools: 1, counts: { read: 0, edit: 0, run: 0, other: 1 }, said: "Two helpers are at work.", finished: 1 });
      expect(closed!.steps).toBeUndefined();
      expect(closed!.subagents.map((s) => [s.name, s.agent, s.status])).toEqual([["Reader", "scout", "working"], ["Writer", "task", "finished"]]);
      expect(closed!.subagents[0]).toMatchObject({ tools: 2, counts: { read: 1, edit: 0, run: 1, other: 0 }, startedAt: NOW - 90_000, last: { label: "ls" } });
      expect(closed!.subagents[0]!.steps).toBeUndefined();

      const [open] = await liveAgents([source(session, true)], new Set(["master", "master/Reader"]), NOW);
      expect(open!.steps!.length).toBe(2);
      expect(open!.subagents[0]).toMatchObject({ assignment: "Read the store", steps: [{ tool: "read" }, { tool: "bash" }] });
      expect(open!.subagents[1]!.steps).toBeUndefined();
    });
  });

  test("a transcript that grew is read again; an agent without one is still listed", async () => {
    await disk({ "main.jsonl": { lines: [user(60, "First")], ago: 50 } }, async (session) => {
      expect((await liveAgents([source(session, true)], new Set(), NOW))[0]!.tools).toBe(0);
      writeFileSync(session, [user(60, "First"), call(5, "bash", { command: "ls" })].join("\n"));
      expect((await liveAgents([source(session, true)], new Set(), NOW))[0]!.tools).toBe(1);
    });
    expect((await liveAgents([source(null, false), source("C:/nowhere/x.jsonl", false)], new Set(), NOW)).map((a) => [a.status, a.subagents.length])).toEqual([["idle", 0], ["idle", 0]]);
  });

  test("a transcript over the read limit keeps its start, its kind and its newest steps, from the disk", async () => {
    const pad = JSON.stringify({ type: "message", id: "p", timestamp: at(60), message: { role: "toolResult", content: [{ type: "text", text: "é".repeat(2000) }] } });
    await disk({ "main/Big.jsonl": { lines: [...head("task"), user(85, "The assignment"), ...Array.from({ length: 1200 }, () => pad), call(3, "edit", { path: "last.ts" })], ago: 3 } }, async (session) => {
      expect(statSync(join(session.slice(0, -6), "Big.jsonl")).size).toBeGreaterThan(4_000_000);
      const [run] = listSubagentRuns(session);
      expect(run).toMatchObject({ agent: "task", assignment: "The assignment", startedAt: NOW - 90_000, tools: 1 });
      expect(run!.steps.at(-1)).toMatchObject({ tool: "edit", label: "last.ts" });
    });
  });
});

describe("status", () => {
  test("a silent subagent waits while its parent works, and was cut off once the parent is long done", () => {
    const quiet = { done: false, lastAt: NOW - 20 * 60_000 };
    expect(runStatus(quiet, true, NOW)).toBe("waiting");
    expect(runStatus(quiet, false, NOW)).toBe("stopped");
    expect(runStatus({ done: false, lastAt: NOW - 5_000 }, false, NOW)).toBe("working");
    expect(runStatus({ done: true, lastAt: NOW }, true, NOW)).toBe("finished");
  });
  test("what needs the user comes first; an agent that waits for its helpers is not idle", () => {
    expect(agentStatus({ busy: true, state: "needs-you" }, null, 3)).toBe("needs-you");
    expect(agentStatus({ busy: true }, { kind: "tool", tool: "wait", label: "wait" }, 1)).toBe("waiting");
    expect(agentStatus({ busy: false }, null, 2)).toBe("waiting");
    expect(agentStatus({ busy: false }, null, 0)).toBe("idle");
  });
});
