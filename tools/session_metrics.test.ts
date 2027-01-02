// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/session_metrics.test.ts - P-COST.1 (ADR-0877): what one turn cost, read from the transcripts.

import { afterEach, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { costSince } from "./session_metrics.ts";

const made: string[] = [];
afterEach(() => { for (const d of made.splice(0)) rmSync(d, { recursive: true, force: true }); });

const T = Date.parse("2026-11-20T12:00:00Z");
const row = (sec: number, message: object): string => JSON.stringify({ type: "message", id: "x", parentId: null, timestamp: new Date(T + sec * 1000).toISOString(), message });
const paid = (sec: number, total: number): string => row(sec, { role: "assistant", usage: { input: 1, cost: { total } } });
function session(lines: string[], subs: Record<string, string[]> = {}): string {
  const dir = mkdtempSync(join(tmpdir(), "lucid-cost-")); made.push(dir);
  writeFileSync(join(dir, "s.jsonl"), lines.join("\n") + "\n");
  for (const [name, l] of Object.entries(subs)) { mkdirSync(join(dir, "s", name, ".."), { recursive: true }); writeFileSync(join(dir, "s", name), l.join("\n") + "\n"); }
  return join(dir, "s.jsonl");
}

test("only this turn's answers count, its subagents' too", async () => {
  const s = session([paid(-60, 40), row(0, { role: "user" }), paid(5, 1), paid(9, 0.5)], { "Old.jsonl": [paid(-50, 7)], "Scout.jsonl": [paid(-1, 9), paid(6, 0.25)], "Scout/Deeper.jsonl": [paid(7, 0.125)] });
  expect(await costSince(s, T)).toBe(1.875);
});
test("a turn longer than the part read first is still read whole, a torn line is passed over", async () => {
  const pad = row(2, { role: "toolResult", content: "x".repeat(300_000) });
  expect(await costSince(session([paid(-9, 40), paid(1, 1), ...Array.from({ length: 12 }, () => pad), paid(8, 2), '{"type":"message","usage'])  , T)).toBe(3);
});
test("a free answer costs 0; no answer, no session and no file are unknown, not 0", async () => {
  expect(await costSince(session([paid(3, 0)]), T)).toBe(0);
  expect(await costSince(session([paid(-3, 4)]), T)).toBeNull();
  expect(await costSince(undefined, T)).toBeNull();
  expect(await costSince(join(tmpdir(), "no-such-session.jsonl"), T)).toBeNull();
});
