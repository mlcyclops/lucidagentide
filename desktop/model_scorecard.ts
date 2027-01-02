// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/model_scorecard.ts - P-MODEL.14 (ADR-0875): the engine's half of the model scorecard.
//
// It keeps ~/.omp/lucid-model-scorecard.{json,md} current and answers the model_plan tool
// (harness/omp/model_plan_extension.ts). Measuring reads gigabytes of transcripts, so it runs as a child process
// (tools/model_scorecard.ts), one at a time, only when a plan is asked for and the stored scorecard is a day old.
// Choosing and wording are pure (harness/brief/model_scorecard.ts); everything else arrives through `deps`.

import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { parseScorecard, planModels, renderPlan, renderScorecard, WORK_KINDS, type ModelPrice, type PlanTask, type Scorecard, type WorkKind } from "../harness/brief/model_scorecard.ts";
import { listPrice } from "./model_pricing.ts";
import type { PerCallModelView } from "./per_call_model.ts";

const STALE_MS = 86_400_000;
/** How long a plan waits for a fresh scorecard: a repeat pass takes seconds, a first one about a minute. */
const WAIT_MS = 20_000;
const MAX_TASKS = 40;

/** Read the stored scorecard, or null when there is none. */
export function readScorecard(path: string): Scorecard | null {
  try { return parseScorecard(readFileSync(path, "utf8")); } catch { return null; }
}

/** The tasks of a model_plan call, checked field by field: the body comes from the agent. */
export function parsePlanTasks(raw: unknown): { ok: true; tasks: PlanTask[] } | { ok: false; error: string } {
  if (!Array.isArray(raw) || raw.length === 0) return { ok: false, error: "tasks must list at least one subagent task" };
  if (raw.length > MAX_TASKS) return { ok: false, error: `at most ${MAX_TASKS} tasks in one plan` };
  const tasks: PlanTask[] = [];
  for (const [n, r] of raw.entries()) {
    const t = (r && typeof r === "object" ? r : {}) as Record<string, unknown>;
    const kind = WORK_KINDS.find((k) => k === t.kind);
    if (!kind) return { ok: false, error: `task ${n + 1}: kind must be one of ${WORK_KINDS.join(", ")}` };
    const name = typeof t.name === "string" ? t.name.replace(/\s+/g, " ").trim().slice(0, 80) : "";
    const model = typeof t.model === "string" ? t.model.trim() : "";
    if (model && !/^[\w.@:/+-]{3,160}$/.test(model)) return { ok: false, error: `task ${n + 1}: model must be one exact provider/model id` };
    tasks.push({ name: name || `Task ${n + 1}`, kind: kind satisfies WorkKind, ...(model ? { model } : {}) });
  }
  return { ok: true, tasks };
}

/** A model served on the user's own hardware has no bill; anything else is priced from the list. */
export function planPrice(model: string, localProviders: ReadonlySet<string>): ModelPrice {
  return localProviders.has(model.slice(0, Math.max(0, model.indexOf("/")))) ? { inPerM: 0, outPerM: 0 } : listPrice(model);
}

export interface ScorecardDeps {
  jsonPath: string;
  mdPath: string;
  /** Run the measuring child to its end; true when it wrote a scorecard. */
  measure: () => Promise<boolean>;
  now: () => number;
  waitMs?: number;
}

export interface PlanContext {
  current: string;
  available: readonly string[];
  localProviders: ReadonlySet<string>;
  perCall: PerCallModelView;
  fullAuto: boolean;
}

export class ModelScorecards {
  readonly #deps: ScorecardDeps;
  #measuring: Promise<boolean> | null = null;
  constructor(deps: ScorecardDeps) { this.#deps = deps; }

  /** The stored scorecard, measured again first when it is old. Waits a bounded time and then answers with what
   *  there is; the measuring goes on, and the next plan reads its result. */
  async #fresh(): Promise<Scorecard | null> {
    const stored = readScorecard(this.#deps.jsonPath);
    if (stored && this.#deps.now() - stored.generatedAt < STALE_MS) return stored;
    this.#measuring ??= this.#deps.measure().catch((e: unknown) => {
      console.error(`[scorecard] measuring failed: ${e instanceof Error ? e.message : String(e)}`);
      return false;
    }).finally(() => { this.#measuring = null; });
    const done = await Promise.race([this.#measuring, Bun.sleep(this.#deps.waitMs ?? WAIT_MS).then(() => false)]);
    return done ? readScorecard(this.#deps.jsonPath) ?? stored : stored;
  }

  /** The plan as the text the agent reads. Writes the markdown scorecard beside it, for the models on offer now. */
  async plan(tasks: readonly PlanTask[], c: PlanContext): Promise<string> {
    const card = await this.#fresh();
    if (!card) return this.#measuring
      ? "The model scorecard is being measured for the first time, which takes about a minute. Call model_plan again then, or spawn without a `model` now."
      : "There is no model scorecard: measuring the transcripts failed (the engine log says why). Spawn without a `model`.";
    const tmp = `${this.#deps.mdPath}.${process.pid}.tmp`;
    writeFileSync(tmp, renderScorecard(card, { available: c.available }), { mode: 0o600 });
    renameSync(tmp, this.#deps.mdPath);
    const plan = planModels({ card, tasks, current: c.current, available: c.available, price: (m) => planPrice(m, c.localProviders) });
    const offReason = c.perCall.clamp === "asksage-lockdown" ? "AskSage lockdown is on" : c.perCall.clamp === "org-model-policy" ? "your organization limits models" : undefined;
    return renderPlan(plan, { current: c.current, perCall: c.perCall.effective, offReason, fullAuto: c.fullAuto, cardPath: this.#deps.mdPath, card });
  }
}
