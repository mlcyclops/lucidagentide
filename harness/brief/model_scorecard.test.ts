// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/brief/model_scorecard.test.ts - P-MODEL.14 (ADR-0875): a model is blamed only for its own mistakes, is never
// chosen on thin or one-sided evidence, and the user hears about cost before a plan runs.

import { describe, expect, test } from "bun:test";
import { buildScorecard, classifyFailure, grantableModels, MIN_RUNS, parseScorecard, planModels, renderPlan, renderScorecard, type ModelPrice, type ModelRun, type PlanTask, type Scorecard } from "./model_scorecard.ts";

const NOW = Date.UTC(2027, 0, 2);
const OPUS = "anthropic/opus", HAIKU = "anthropic/haiku", ASTRA = "openai/astra";
const PRICES: Record<string, ModelPrice> = { [OPUS]: { inPerM: 4, outPerM: 20 }, [HAIKU]: { inPerM: 0.1, outPerM: 0.5 }, [ASTRA]: { inPerM: 8, outPerM: 40 } };
const price = (m: string): ModelPrice => PRICES[m] ?? { inPerM: 3, outPerM: 15 };

const run = (model: string, o: Partial<ModelRun> = {}): ModelRun => ({
  model, kind: "explore", source: "subagent", ts: NOW, ms: 60_000, calls: 40, fails: {}, checks: 0, passed: 0, providerError: false, costUsd: 2,
  tokens: { input: 1000, output: 20_000, cacheRead: 2_000_000, cacheWrite: 100_000 }, ...o,
});
const runs = (n: number, model: string, o: Partial<ModelRun> = {}): ModelRun[] => Array.from({ length: n }, () => run(model, o));
const card = (...r: ModelRun[][]): Scorecard => buildScorecard(r.flat(), { now: NOW, days: 30 });
const plan = (c: Scorecard, tasks: PlanTask[], o: { current?: string; available?: string[] } = {}) =>
  planModels({ card: c, tasks, current: o.current ?? OPUS, available: o.available ?? [OPUS, HAIKU, ASTRA], price });
const explore: PlanTask = { name: "Map", kind: "explore" }, build: PlanTask = { name: "Fix", kind: "build" };

describe("classifyFailure", () => {
  // Real texts from recorded sessions.
  const cases: [string, string, string][] = [
    ["bash", 'Tool "bash" requires approval but no interactive UI available. Options: 1. Set tools.approvalMode: yolo', "refused"],
    ["edit", 'Refused by the LUCID checkout gate: handoff.md is being edited by "other"', "refused"],
    ["read", "Blocked by LucidAgentIDE security gate: fail-closed: scan unavailable (scanner stdin not writable)", "environment"],
    ["grep", "Cannot search https://x.test Failed to fetch URL (HTTP 404)", "environment"],
    ["bash", "3 tests failed\n[exit code 1]", "command"],
    ["bash", "curl: (6) Could not resolve host\n[exit code 6]", "command"],
    ["bash", "bash: -c: line 1: syntax error near unexpected token `{'", "model"],
    ["read", "Path 'src/nope.ts' not found", "model"],
    ["write", 'Validation failed for tool "write": - content: content must be a string (was missing)', "model"],
    ["edit", "Could not find a close enough match in a.ts", "model"],
  ];
  test.each(cases)("%s: %s", (tool, text, cause) => expect(classifyFailure(tool, text).cause).toBe(cause as never));
});

describe("planModels", () => {
  test("explore goes to the cheap model with a good record, and the saving is shown", () => {
    const p = plan(card(runs(30, OPUS), runs(30, HAIKU, { costUsd: 0.05 })), [explore]);
    expect(p.picks[0]!.model).toBe(HAIKU);
    expect(p.total!.typical).toBeCloseTo(0.05);
    expect(p.baseline).toBeCloseTo(2);
    expect(p.concerns).toEqual([]);
  });

  test("calls LUCID refused never count against a model", () => {
    const refused = { "refused|approval asked where nobody could answer": 30 };
    expect(plan(card(runs(30, OPUS), runs(30, HAIKU, { costUsd: 0.05, fails: refused })), [explore]).picks[0]!.model).toBe(HAIKU);
    expect(plan(card(runs(30, OPUS), runs(30, HAIKU, { costUsd: 0.05, fails: { "model|malformed arguments": 30 } })), [explore]).picks[0]!.model).toBe(OPUS);
  });

  test("too few runs, or a model the picker does not offer, is never picked", () => {
    expect(plan(card(runs(30, OPUS), runs(MIN_RUNS - 1, HAIKU, { costUsd: 0.05 })), [explore]).picks[0]!.model).toBe(OPUS);
    expect(plan(card(runs(30, OPUS), runs(30, HAIKU, { costUsd: 0.05 })), [explore], { available: [OPUS] }).picks[0]!.model).toBe(OPUS);
  });

  test("a model that only looks cheap because its jobs were short is not picked: its list price is higher", () => {
    const c = card(runs(30, OPUS, { kind: "build", checks: 4, passed: 4 }), runs(30, ASTRA, { kind: "build", checks: 4, passed: 4, costUsd: 0.5 }));
    expect(plan(c, [build]).picks[0]!.model).toBe(OPUS);
  });

  test("a cheap builder whose work fails its checks, or was never checked, is not picked", () => {
    const opus = runs(30, OPUS, { kind: "build", checks: 4, passed: 4 });
    const cheap = { kind: "build", costUsd: 0.05 } as const;
    expect(plan(card(opus, runs(30, HAIKU, { ...cheap, checks: 4, passed: 2 })), [build]).picks[0]!.model).toBe(OPUS);
    expect(plan(card(opus, runs(30, HAIKU, cheap)), [build]).picks[0]!.model).toBe(OPUS);
    expect(plan(card(opus, runs(30, HAIKU, { ...cheap, checks: 4, passed: 4 })), [build]).picks[0]!.model).toBe(HAIKU);
  });

  test("a model that keeps losing runs to its provider is not picked", () => {
    const c = card(runs(30, OPUS), runs(24, HAIKU, { costUsd: 0.05 }), runs(6, HAIKU, { costUsd: 0.05, providerError: true }));
    expect(plan(c, [explore]).picks[0]!.model).toBe(OPUS);
  });

  test("reviews and designs stay on the session's model however cheap another one is", () => {
    const c = card(runs(30, OPUS, { kind: "review" }), runs(30, HAIKU, { kind: "review", costUsd: 0.01 }));
    expect(plan(c, [{ name: "Check", kind: "review" }]).picks[0]!.model).toBe(OPUS);
  });

  test("a dearer model asked for by name is kept and every cost concern is raised", () => {
    const text = plan(card(runs(30, OPUS, { costUsd: 6 })), [{ ...explore, model: ASTRA }]).concerns.join("\n");
    expect(text).toContain("costs more than leaving every task on");
    expect(text).toContain("Large spend");
    expect(text).toContain("2.0 times the price");
    expect(text).toContain("another provider (openai)");
    expect(text).toContain(`fewer than ${MIN_RUNS} explore runs`);
  });

  test("a large plan is raised even when nothing changes model; an unpriced one says so", () => {
    expect(plan(card(runs(30, OPUS)), Array.from({ length: 6 }, () => explore)).concerns.join()).toContain("Large spend");
    const none = plan(card(runs(30, OPUS)), [build]);
    expect(none.total).toBeNull();
    expect(none.concerns.join()).toContain("cost is unknown");
  });

  test("a free local session model does not divide by zero", () => {
    const c = card(runs(30, OPUS));
    const p = planModels({ card: c, tasks: [{ ...explore, model: OPUS }], current: "dgx/glm", available: [OPUS, "dgx/glm"], price: (m) => (m === "dgx/glm" ? { inPerM: 0, outPerM: 0 } : price(m)) });
    expect(p.baseline).toBe(0);
    expect(p.concerns.join()).toContain("is free");
  });
});

describe("renderPlan", () => {
  const c = card(runs(30, OPUS), runs(30, HAIKU, { costUsd: 0.05 }));
  const o = { current: OPUS, perCall: "on", fullAuto: false, cardPath: "card.md", card: c } as const;
  const dear = plan(c, [{ ...explore, model: ASTRA }]);

  test("with a concern the agent waits for the user, except in full auto, where it says it and goes on", () => {
    expect(renderPlan(dear, o)).toContain("wait for their answer");
    expect(renderPlan(dear, { ...o, fullAuto: true })).toContain("go on without waiting");
  });
  test("with the setting off the plan is advice and names the setting", () => {
    const text = renderPlan(plan(c, [explore]), { ...o, perCall: "off" });
    expect(text).toContain("advice only");
    expect(text).toContain("Settings > Subagents");
  });
});

describe("the stored scorecard", () => {
  test("round-trips, and anything else reads as none", () => {
    const c = card(runs(3, OPUS));
    expect(parseScorecard(JSON.stringify(c))).toEqual(c);
    for (const t of ["", "null", "[]", '{"v":2}']) expect(parseScorecard(t)).toBeNull();
  });
  test("the markdown lists only models on offer and keeps harness failures out of the tables", () => {
    const c = card(runs(20, OPUS, { fails: { "environment|timeout": 2 } }), runs(20, HAIKU));
    const md = renderScorecard(c, { available: [OPUS] });
    expect(md).not.toContain(HAIKU);
    expect(md).toContain("| timeout | 40 | 1 |");
    expect(md).toContain(`| ${OPUS} | 20 | 0.0`);
  });
  test("only models with a record here, offered here, may be granted", () => {
    const c = card(runs(20, OPUS), runs(MIN_RUNS, HAIKU), runs(3, ASTRA));
    expect(grantableModels(c, [OPUS, HAIKU, ASTRA])).toEqual([OPUS, HAIKU]);
    expect(grantableModels(c, [HAIKU])).toEqual([HAIKU]);
    expect(grantableModels(null, [OPUS])).toEqual([]);
  });
});
