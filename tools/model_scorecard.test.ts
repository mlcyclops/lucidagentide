// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/model_scorecard.test.ts - P-MODEL.14 (ADR-0875): transcripts in omp's format become runs, subagents included,
// and nothing a prompt or a tool said is stored.

import { afterAll, expect, test } from "bun:test";
import { appendFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { measureModels, readTranscript } from "./model_scorecard.ts";

const dir = mkdtempSync(join(tmpdir(), "lucid-scorecard-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

const T0 = Date.now() - 3_600_000;
let clock = 0, ids = 0;
const line = (o: Record<string, unknown>): string => `${JSON.stringify({ type: o.type, ...o, timestamp: new Date(T0 + 1000 * clock++).toISOString() })}\n`;
const user = (attribution = "user"): string => line({ type: "message", message: { role: "user", attribution, content: [{ type: "text", text: "SECRET-PROMPT" }] } });
const call = (name: string, args: Record<string, unknown>, o: { model?: string; stopReason?: string } = {}): { id: string; text: string } => {
  const id = `c${ids++}`;
  return { id, text: line({ type: "message", message: { role: "assistant", provider: "anthropic", model: o.model ?? "opus", stopReason: o.stopReason ?? "toolUse", content: [{ type: "toolCall", id, name, arguments: args }], usage: { input: 1, output: 2, cacheRead: 3, cacheWrite: 4, cost: { total: 0.5 } } } }) };
};
const result = (id: string, toolName: string, text: string, isError = false): string => line({ type: "message", message: { role: "toolResult", toolCallId: id, toolName, isError, content: [{ type: "text", text }] } });
const step = (name: string, args: Record<string, unknown>, out: string, isError = false, model?: string): string => { const c = call(name, args, { model }); return c.text + result(c.id, name, out, isError); };
const file = (name: string, text: string): string => { const p = join(dir, name); writeFileSync(p, text); return p; };

test("a main session gives one run per user turn; a note from an agent does not start one", async () => {
  const p = file("main.jsonl", user() + step("read", { path: "a" }, "ok") + user("agent") + step("read", { path: "b" }, "ok") + user() + step("edit", { path: "a" }, "done"));
  const { runs } = await readTranscript(p, false);
  expect(runs.map((r) => [r.model, r.kind, r.source, r.calls, r.costUsd])).toEqual([["anthropic/opus", "explore", "main", 2, 1], ["anthropic/opus", "build", "main", 1, 0.5]]);
});

test("checks count only after a change, and a piped one that failed inside is not a pass", async () => {
  const p = file("checks.jsonl", user() + step("bash", { command: "bun test a" }, "1 fail", true) + step("edit", {}, "done")
    + step("bash", { command: "bun test a | tail -3" }, " 4 pass\n 1 fail") + step("bash", { command: "bun test a" }, " 5 pass\n 0 fail") + step("bash", { command: "bun run typecheck" }, "ok"));
  const { runs } = await readTranscript(p, false);
  expect(runs[0]).toMatchObject({ checks: 3, passed: 2, fails: { "command|command returned an error": 1 } });
});

test("a check in the background is judged by its real result", async () => {
  const c = call("bash", { command: "make test" });
  const p = file("bg.jsonl", user() + step("write", {}, "ok") + c.text + result(c.id, "bash", "[backgrounded as t, deadline 300s total]")
    + line({ type: "custom", customType: "job_result", data: { toolCallId: c.id, toolName: "bash", result: { content: [{ type: "text", text: "boom" }], details: { exitCode: 2 } } } }));
  expect((await readTranscript(p, false)).runs[0]).toMatchObject({ checks: 1, passed: 0 });
});

test("a refused check is no check, and work written from the shell is a build", async () => {
  const p = file("shell.jsonl", user() + step("bash", { command: "cat > src/a.ts <<'E'\nx\nE" }, "") + step("bash", { command: "bun test" }, 'Tool "bash" requires approval but no interactive UI available.', true)
    + user() + step("bash", { command: "ls 2>/dev/null > /tmp/out; rg 'a => b' src" }, "x"));
  const { runs } = await readTranscript(p, false);
  expect(runs[0]).toMatchObject({ kind: "build", checks: 0 });
  expect(runs[1]!.kind).toBe("explore");
});

test("a run two models shared is left out, and a provider error is seen", async () => {
  const mixed = file("mixed.jsonl", user() + step("read", {}, "ok") + step("read", {}, "ok", false, "haiku"));
  expect(await readTranscript(mixed, false)).toMatchObject({ runs: [], mixed: 1 });
  const broke = file("broke.jsonl", user() + step("read", {}, "ok") + call("read", {}, { stopReason: "error" }).text);
  expect((await readTranscript(broke, false)).runs[0]!.providerError).toBe(true);
});

test("the sessions tree: subagents found by depth and named by their agent, torn lines skipped, unchanged files not read again", async () => {
  const root = join(dir, "sessions"), project = join(root, "--p--"), subs = join(project, "s1");
  mkdirSync(subs, { recursive: true });
  writeFileSync(join(project, "s1.jsonl"), user() + step("read", {}, "SECRET-OUTPUT") + '{"type":"message","mess');
  writeFileSync(join(subs, "Check.jsonl"), line({ type: "session_init", agent: "reviewer" }) + user("agent") + step("read", {}, "ok"));
  const out = join(dir, "card.json");
  const first = await measureModels({ root, out });
  expect(first.read).toBe(2);
  expect(first.card.stats.map((s) => [s.kind, s.subagentRuns]).sort()).toEqual([["explore", 0], ["review", 1]]);
  expect((await measureModels({ root, out })).read).toBe(0);
  appendFileSync(join(subs, "Check.jsonl"), step("read", {}, "ok"));
  const third = await measureModels({ root, out });
  expect(third.read).toBe(1);
  expect(third.card.stats.find((s) => s.kind === "review")!.calls).toBe(2);
  for (const f of [out, out.replace(".json", ".cache.json")]) expect(readFileSync(f, "utf8")).not.toContain("SECRET");
});
