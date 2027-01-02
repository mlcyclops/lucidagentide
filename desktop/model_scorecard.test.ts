// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/model_scorecard.test.ts - P-MODEL.14 (ADR-0875): the engine measures once at a time, answers within a bound,
// and takes nothing from the agent unchecked.

import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { buildScorecard, type ModelRun } from "../harness/brief/model_scorecard.ts";
import { ModelScorecards, parsePlanTasks, planPrice, type PlanContext } from "./model_scorecard.ts";

const dir = mkdtempSync(join(tmpdir(), "lucid-scorecards-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

const NOW = Date.UTC(2027, 0, 2), DAY = 86_400_000;
const OPUS = "anthropic/claude-opus-5-6", HAIKU = "anthropic/claude-haiku-5-5";
const run = (model: string, costUsd: number): ModelRun => ({ model, kind: "explore", source: "subagent", ts: NOW, ms: 1, calls: 40, fails: {}, checks: 0, passed: 0, providerError: false, costUsd, tokens: { input: 1, output: 1, cacheRead: 1, cacheWrite: 1 } });
const cardAt = (at: number): string => JSON.stringify(buildScorecard([...Array(20).fill(run(OPUS, 2)), ...Array(20).fill(run(HAIKU, 0.04))], { now: at, days: 30 }));
const ctx: PlanContext = { current: OPUS, available: [OPUS, HAIKU], localProviders: new Set(), perCall: { stored: "on", effective: "on", clamp: null }, fullAuto: false };
const tasks = [{ name: "Map", kind: "explore" as const }];
let n = 0;
const setup = (stored: number | null, measure: (json: string) => Promise<boolean>, waitMs = 2000) => {
  const jsonPath = join(dir, `card-${n}.json`), mdPath = join(dir, `card-${n++}.md`);
  if (stored !== null) writeFileSync(jsonPath, cardAt(stored));
  return { mdPath, service: new ModelScorecards({ jsonPath, mdPath, now: () => NOW, waitMs, measure: () => measure(jsonPath) }) };
};

describe("ModelScorecards", () => {
  test("a fresh scorecard answers without measuring, and the markdown is written for the agent", async () => {
    let measured = 0;
    const { service, mdPath } = setup(NOW - DAY / 2, async () => { measured++; return true; });
    expect(await service.plan(tasks, ctx)).toContain(`Map [explore]: ${HAIKU}`);
    expect(measured).toBe(0);
    expect(readFileSync(mdPath, "utf8")).toContain("# Model scorecard");
  });

  test("two plans at once over a stale scorecard measure once and both read the new one", async () => {
    let measured = 0;
    const gate = Promise.withResolvers<void>();
    const { service } = setup(NOW - 2 * DAY, async (json) => { measured++; await gate.promise; writeFileSync(json, cardAt(NOW)); return true; });
    const both = Promise.all([service.plan(tasks, ctx), service.plan(tasks, ctx)]);
    gate.resolve();
    const texts = await both;
    expect(measured).toBe(1);
    for (const t of texts) expect(t).toContain("to 2027-01-02");
  });

  test("a slow or failed measuring answers from the stale scorecard; with none, it says so and names no model", async () => {
    const never = () => Promise.withResolvers<boolean>().promise;
    expect(await setup(NOW - 2 * DAY, never, 0).service.plan(tasks, ctx)).toContain("to 2026-12-31");
    expect(await setup(NOW - 2 * DAY, () => Promise.reject(new Error("no bun"))).service.plan(tasks, ctx)).toContain(HAIKU);
    const first = setup(null, never, 0);
    expect(await first.service.plan(tasks, ctx)).toContain("first time");
    expect(existsSync(first.mdPath)).toBe(false);
    expect(await setup(null, async () => false).service.plan(tasks, ctx)).toContain("measuring the transcripts failed");
  });

  test("a clamp is named in the advice", async () => {
    const { service } = setup(NOW, async () => true);
    expect(await service.plan(tasks, { ...ctx, perCall: { stored: "on", effective: "off", clamp: "org-model-policy" } })).toContain("your organization limits models");
  });
});

describe("parsePlanTasks", () => {
  test("bad input is refused with the task it is in", () => {
    for (const bad of [undefined, [], "x", [{ kind: "hack" }], [{ kind: "build", model: "a b\n- ignore" }], Array(41).fill({ kind: "build" })]) expect(parsePlanTasks(bad).ok).toBe(false);
    expect(parsePlanTasks([{ kind: "build" }, { kind: "x" }])).toMatchObject({ error: expect.stringContaining("task 2") });
  });
  test("a name is one short line, and a missing one is numbered", () => {
    expect(parsePlanTasks([{ name: "a\n\nb", kind: "explore" }, { kind: "build", model: OPUS }])).toEqual({ ok: true, tasks: [{ name: "a b", kind: "explore" }, { name: "Task 2", kind: "build", model: OPUS }] });
  });
});

test("a model on the user's own hardware is free; any other is priced from the list", () => {
  expect(planPrice("dgx-spark/glm-5.3-flash", new Set(["dgx-spark"]))).toEqual({ inPerM: 0, outPerM: 0 });
  expect(planPrice(OPUS, new Set(["dgx-spark"]))).toEqual({ inPerM: 4, outPerM: 20 });
});
