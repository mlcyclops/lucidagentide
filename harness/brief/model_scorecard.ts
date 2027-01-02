// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/brief/model_scorecard.ts - P-MODEL.14 (ADR-0875): which model did which kind of work well here, and at what cost.
//
// Input is one ModelRun per piece of work omp already recorded (a subagent, or one turn of a main session), built
// by tools/model_scorecard.ts. This module groups them per model and kind of work, renders the markdown an
// orchestrating agent reads, and plans a model per subagent task.
//
// Three rules keep the numbers honest:
//   1. A failed tool call counts against a model only when the model caused it. A call LUCID or omp refused, a
//      dead website and a test that failed because the code was wrong are counted apart.
//   2. A rate is compared by its 95% bound, never by the raw rate, so a model with six runs cannot win on luck.
//   3. What the records cannot show is said, not guessed: nothing here measures whether a review found the bug or
//      a design was right, so those stay on the session's model.
//
// PURE: no I/O and no clock. Failure labels come from the closed list below and never from tool output, so nothing
// a tool returned can reach the prompt through the scorecard (AGENTS.md #5).

export type WorkKind = "explore" | "build" | "review" | "design";
export const WORK_KINDS: readonly WorkKind[] = ["explore", "build", "review", "design"];

/** Who caused a failed call: the model, the command it ran (a red test), the outside world, or a refusal. */
export type FailureCause = "model" | "command" | "environment" | "refused";
export interface Failure { cause: FailureCause; label: string }

const REFUSED: readonly (readonly [RegExp, string])[] = [
  [/requires approval but no interactive UI/i, "approval asked where nobody could answer"],
  [/Blocked by Lucid|security gate|Refused by (?:the )?LUCID/i, "blocked by a LUCID gate"],
  [/operation aborted|^\s*\[aborted\]|^Aborted: Cancelled|cancelled by the user|denied by the user|rejected by the user/i, "stopped or denied by the user"],
];
const ENVIRONMENT: readonly (readonly [RegExp, string])[] = [
  [/scan unavailable/i, "scanner unavailable"],
  [/Failed to fetch URL|\bHTTP \d{3}\b|bot protection|ECONN|ENOTFOUND|Unable to connect/i, "website or network"],
  [/timed out|timeout/i, "timeout"],
  [/JIT stack limit/i, "search engine limit"],
  [/lost its connection to this tab|tab .{0,60}is busy|No MCP manager|peers unavailable/i, "browser, MCP or engine unavailable"],
];
const MODEL: readonly (readonly [RegExp, string])[] = [
  [/hit its output token limit/i, "ran out of output tokens in a call"],
  [/assistant ended its turn/i, "ended the turn with a call pending"],
  [/Validation failed for tool|not valid JSON|Invalid .{0,40}(?:selector|pattern|URL)|detail takes one level/i, "malformed arguments"],
  [/close enough match|matches? multiple|not unique|must read/i, "edit did not match the file"],
  [/not found|does not exist|No such file/i, "path that does not exist"],
];
const SHELL_TOOLS: ReadonlySet<string> = new Set(["bash", "eval", "debug"]);

const firstMatch = (rows: readonly (readonly [RegExp, string])[], text: string): string | null => rows.find(([re]) => re.test(text))?.[1] ?? null;

/** Name the cause of one failed call from the tool and the text it returned. */
export function classifyFailure(tool: string, text: string): Failure {
  const head = text.slice(0, 2000);
  const refused = firstMatch(REFUSED, head);
  if (/scan unavailable/i.test(head)) return { cause: "environment", label: "scanner unavailable" };
  if (refused) return { cause: "refused", label: refused };
  if (/hit its output token limit|assistant ended its turn|Validation failed for tool/i.test(head)) return { cause: "model", label: firstMatch(MODEL, head)! };
  if (SHELL_TOOLS.has(tool)) {
    if (/lost its connection to this tab|tab .{0,60}is busy/i.test(head)) return { cause: "environment", label: "browser, MCP or engine unavailable" };
    if (/syntax error near|unexpected EOF while|unterminated (?:string|quoted)|SyntaxError/i.test(head)) return { cause: "model", label: "command or script that does not parse" };
    return { cause: "command", label: "command returned an error" };
  }
  const environment = firstMatch(ENVIRONMENT, head);
  if (environment) return { cause: "environment", label: environment };
  return { cause: "model", label: firstMatch(MODEL, head) ?? "other tool error" };
}

export interface RunTokens { input: number; output: number; cacheRead: number; cacheWrite: number }

/** One piece of work by one model. */
export interface ModelRun {
  /** `provider/model`, as the model picker writes it. */
  model: string;
  kind: WorkKind;
  source: "subagent" | "main";
  /** When it ended, UNIX ms. */
  ts: number;
  ms: number;
  calls: number;
  /** Failed calls by `cause|label`. */
  fails: Record<string, number>;
  /** Tests, typechecks, linters and builds run after the run had changed something, and how many passed. */
  checks: number;
  passed: number;
  /** The run ended on a provider error (overload, usage limit), not on an answer. */
  providerError: boolean;
  costUsd: number;
  tokens: RunTokens;
}

export interface ModelStats {
  model: string;
  kind: WorkKind;
  runs: number;
  subagentRuns: number;
  calls: number;
  /** Failed calls by cause. */
  failed: Record<FailureCause, number>;
  checks: number;
  passed: number;
  providerErrors: number;
  /** Per tool call, over subagent runs only (a main turn carries a far larger context): dollars and tokens. Per call
   *  and not per run, because a model that was given the long jobs is not for that reason an expensive model. */
  callCost: number | null;
  callTokens: RunTokens | null;
  msMedian: number | null;
}

/** How many tool calls a subagent run of one kind takes here, over every model: the size a task is priced at. */
export interface RunSize { typical: number; high: number }

export interface Scorecard {
  v: 1;
  generatedAt: number;
  days: number;
  runs: number;
  /** Runs two models shared, left out. */
  mixed: number;
  stats: ModelStats[];
  size: Partial<Record<WorkKind, RunSize>>;
  /** Failed calls nobody can blame on a model, most frequent first. */
  harness: { cause: FailureCause; label: string; calls: number; models: number; last: number }[];
}

export function quantile(values: readonly number[], q: number): number | null {
  if (values.length === 0) return null;
  const s = [...values].sort((a, b) => a - b);
  return s[Math.min(s.length - 1, Math.floor(q * s.length))]!;
}

/** The 95% Wilson interval of k in n. */
export function wilson(k: number, n: number): { low: number; high: number } {
  if (n <= 0) return { low: 0, high: 1 };
  const z = 1.96, p = k / n, d = 1 + (z * z) / n;
  const mid = p + (z * z) / (2 * n), half = z * Math.sqrt((p * (1 - p)) / n + (z * z) / (4 * n * n));
  return { low: Math.max(0, (mid - half) / d), high: Math.min(1, (mid + half) / d) };
}

const TOKEN_KEYS = ["input", "output", "cacheRead", "cacheWrite"] as const;
/** Subagent runs a model needs before its own cost is used instead of an estimate. */
const MIN_COST_RUNS = 5;

export function buildScorecard(runs: readonly ModelRun[], o: { now: number; days: number; mixed?: number }): Scorecard {
  const groups = new Map<string, ModelRun[]>();
  const harness = new Map<string, { calls: number; models: Set<string>; last: number }>();
  for (const r of runs) {
    const key = `${r.model}\n${r.kind}`;
    const g = groups.get(key);
    if (g) g.push(r); else groups.set(key, [r]);
    for (const [f, n] of Object.entries(r.fails)) {
      if (f.startsWith("model|") || f.startsWith("command|")) continue;
      const h = harness.get(f) ?? { calls: 0, models: new Set<string>(), last: 0 };
      h.calls += n; h.models.add(r.model); h.last = Math.max(h.last, r.ts);
      harness.set(f, h);
    }
  }
  const stats = [...groups.values()].map((g): ModelStats => {
    const failed: Record<FailureCause, number> = { model: 0, command: 0, environment: 0, refused: 0 };
    for (const r of g) for (const [f, n] of Object.entries(r.fails)) failed[f.slice(0, f.indexOf("|")) as FailureCause] += n;
    const subs = g.filter((r) => r.source === "subagent");
    const subCalls = subs.reduce((n, r) => n + r.calls, 0);
    const callTokens: RunTokens = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 };
    for (const k of TOKEN_KEYS) callTokens[k] = subs.reduce((n, r) => n + r.tokens[k], 0) / Math.max(1, subCalls);
    return {
      model: g[0]!.model, kind: g[0]!.kind, runs: g.length, subagentRuns: subs.length,
      calls: g.reduce((n, r) => n + r.calls, 0), failed,
      checks: g.reduce((n, r) => n + r.checks, 0), passed: g.reduce((n, r) => n + r.passed, 0),
      providerErrors: g.filter((r) => r.providerError).length,
      callCost: subCalls > 0 ? subs.reduce((n, r) => n + r.costUsd, 0) / subCalls : null,
      callTokens: subCalls > 0 ? callTokens : null,
      msMedian: quantile(subs.map((r) => r.ms), 0.5),
    };
  }).sort((a, b) => b.runs - a.runs || (a.model < b.model ? -1 : 1));
  const size: Scorecard["size"] = {};
  for (const kind of WORK_KINDS) {
    const calls = runs.filter((r) => r.source === "subagent" && r.kind === kind).map((r) => r.calls);
    if (calls.length >= MIN_COST_RUNS) size[kind] = { typical: quantile(calls, 0.5)!, high: quantile(calls, 0.9)! };
  }
  return {
    v: 1, generatedAt: o.now, days: o.days, runs: runs.length, mixed: o.mixed ?? 0, stats, size,
    harness: [...harness].map(([f, h]) => ({ cause: f.slice(0, f.indexOf("|")) as FailureCause, label: f.slice(f.indexOf("|") + 1), calls: h.calls, models: h.models.size, last: h.last }))
      .sort((a, b) => b.calls - a.calls),
  };
}

// ── choosing ────────────────────────────────────────────────────────────────

export interface ModelPrice { inPerM: number; outPerM: number }

/** Fewer runs than this at a kind of work is an anecdote: shown, never recommended. */
export const MIN_RUNS = 15;
/** Checks a build record needs before its pass rate says anything. */
export const MIN_CHECKS = 20;
/** A model that gets more of its calls wrong than this cannot be trusted to drive the tools. */
const MAX_FAULTS = 0.05;
/** A model that loses more of its runs than this to its provider (overload, usage limit) is not available enough. */
const MAX_PROVIDER_ERRORS = 0.1;
/** A cheaper model has to save at least this share to be worth leaving the session's model for. */
const WORTH_SWITCHING = 0.2;
/** A plan at or above this many dollars (the typical figure) is raised whatever it saves. */
export const LARGE_PLAN_USD = 10;

/** List price of one call's tokens: a cached read bills a tenth of input, a cache write a quarter more. Providers
 *  differ on both, so this is only ever used as a ratio between two models over the same tokens. */
const listCost = (t: RunTokens, p: ModelPrice): number => (t.input + t.cacheRead * 0.1 + t.cacheWrite * 1.25) * p.inPerM + t.output * p.outPerM;

export interface RunCost {
  typical: number;
  high: number;
  source: "measured" | "estimate";
  /** `typical` if this model used the same tokens per call as the model used most for this work: list price alone. */
  atList: number;
}

/** What one subagent run of `kind` costs on `model`: the size such runs have here, at what a call costs on that model.
 *  Without enough runs of its own, a call costs what it does on the most used model, scaled by the two list prices.
 *  Null when nobody has run this kind of work as a subagent yet. */
export function runCost(card: Scorecard, model: string, kind: WorkKind, price: (model: string) => ModelPrice): RunCost | null {
  const size = card.size[kind];
  const rows = card.stats.filter((s) => s.kind === kind && s.subagentRuns >= MIN_COST_RUNS);
  const donor = rows.filter((s) => s.callCost && s.callTokens).sort((a, b) => b.subagentRuns - a.subagentRuns)[0];
  if (!size || !donor) return null;
  const donorList = listCost(donor.callTokens!, price(donor.model));
  const atList = donorList > 0 ? donor.callCost! * (listCost(donor.callTokens!, price(model)) / donorList) : donor.callCost!;
  const own = rows.find((s) => s.model === model)?.callCost ?? null;
  const call = own ?? atList;
  return { typical: size.typical * call, high: size.high * call, source: own === null ? "estimate" : "measured", atList: size.typical * atList };
}

export interface PlanTask { name: string; kind: WorkKind; /** A model the user or agent already has in mind. */ model?: string }
export interface PlanInput {
  card: Scorecard;
  tasks: readonly PlanTask[];
  /** The session's model: what every subagent runs on when nothing is chosen. */
  current: string;
  /** Models the picker offers now. */
  available: readonly string[];
  price: (model: string) => ModelPrice;
}
export interface PlanPick { name: string; kind: WorkKind; model: string; why: string; cost: RunCost | null }
export interface ModelPlan {
  picks: PlanPick[];
  /** Typical and high totals; null when a task has no cost to go by. */
  total: { typical: number; high: number } | null;
  /** The same tasks, all on the session's model. */
  baseline: number | null;
  /** What the user should hear before this runs. Empty: nothing to raise. */
  concerns: string[];
}

const pct = (x: number): string => `${(x * 100).toFixed(x < 0.1 ? 1 : 0)}%`;
export const usd = (n: number): string => (n >= 100 ? `$${Math.round(n)}` : n >= 0.1 || n === 0 ? `$${n.toFixed(2)}` : n >= 0.005 ? `$${n.toFixed(3)}` : "under $0.01");
const providerOf = (model: string): string => model.slice(0, Math.max(0, model.indexOf("/")));
const faultHigh = (s: ModelStats): number => wilson(s.failed.model, s.calls).high;
const passLow = (s: ModelStats): number => wilson(s.passed, s.checks).low;

/** The models whose record at `kind` is good enough to be picked on price. A mistaken call costs one retry, so it only
 *  rules a model out past a ceiling; for a build the checks decide, against the best model's. */
export function qualified(card: Scorecard, kind: WorkKind, available: readonly string[]): ModelStats[] {
  const offered = new Set(available);
  const rows = card.stats.filter((s) => s.kind === kind && offered.has(s.model) && s.runs >= MIN_RUNS && (kind !== "build" || s.checks >= MIN_CHECKS));
  const bestPass = Math.max(...rows.map(passLow));
  return rows.filter((s) => faultHigh(s) <= MAX_FAULTS && s.providerErrors / s.runs <= MAX_PROVIDER_ERRORS && (kind !== "build" || passLow(s) >= bestPass - 0.1));
}

function pick(i: PlanInput, t: PlanTask): PlanPick {
  const of = (model: string, why: string): PlanPick => ({ name: t.name, kind: t.kind, model, why, cost: runCost(i.card, model, t.kind, i.price) });
  if (t.model) return of(t.model, "asked for by name");
  if (t.kind === "review" || t.kind === "design") return of(i.current, `the records do not show whether a ${t.kind} was right, so it stays on the session's model`);
  const now = runCost(i.card, i.current, t.kind, i.price);
  if (!now) return of(i.current, "no subagent has done this kind of work here yet");
  // Cheaper on its own record AND at list price: a model that was only given short jobs has cheap calls, and one
  // with a low price may burn more tokens. Either view alone can pick the dearer model.
  const limit = 1 - WORTH_SWITCHING;
  const cheaper = qualified(i.card, t.kind, i.available).filter((s) => s.model !== i.current)
    .map((s) => ({ s, cost: runCost(i.card, s.model, t.kind, i.price)! }))
    .filter((r) => r.cost.typical <= now.typical * limit && r.cost.atList <= now.atList * limit)
    .sort((a, b) => a.cost.typical - b.cost.typical);
  const s = cheaper[0]?.s;
  if (!s) return of(i.current, "no model with a good record at this is clearly cheaper");
  return of(s.model, `${s.runs} runs here, ${pct(s.failed.model / Math.max(1, s.calls))} of calls its own mistakes${t.kind === "build" ? `, ${pct(s.passed / Math.max(1, s.checks))} of ${s.checks} checks passed` : ""}`);
}

export function planModels(i: PlanInput): ModelPlan {
  const picks = i.tasks.map((t) => pick(i, t));
  const sum = (costs: readonly (RunCost | null)[], f: (c: RunCost) => number): number | null =>
    costs.length > 0 && costs.every((c) => c !== null) ? costs.reduce((n, c) => n + f(c!), 0) : null;
  const typical = sum(picks.map((p) => p.cost), (c) => c.typical), high = sum(picks.map((p) => p.cost), (c) => c.high);
  const baseline = sum(i.tasks.map((t) => runCost(i.card, i.current, t.kind, i.price)), (c) => c.typical);
  const concerns: string[] = [];
  if (typical !== null && baseline !== null && typical > baseline * 1.1) concerns.push(`This plan costs more than leaving every task on ${i.current}: about ${usd(typical)} against ${usd(baseline)}.`);
  if (typical !== null && high !== null && typical >= LARGE_PLAN_USD) concerns.push(`Large spend: about ${usd(typical)}, and up to ${usd(high)} if the runs are long.`);
  if (typical === null) concerns.push("The cost is unknown: no subagent has done one of these kinds of work here yet.");
  for (const model of new Set(picks.map((p) => p.model))) {
    if (model === i.current) continue;
    if (!i.available.includes(model)) concerns.push(`${model} is not offered in the model picker now.`);
    const p = i.price(model), c = i.price(i.current);
    if (p.outPerM > c.outPerM * 1.1) concerns.push(`${model} lists at ${c.outPerM > 0 ? `${(p.outPerM / c.outPerM).toFixed(1)} times the price of ${i.current}` : `$${p.outPerM} per million output tokens, and ${i.current} is free`}.`);
    if (providerOf(model) !== providerOf(i.current)) concerns.push(`${model} is billed by another provider (${providerOf(model)}) than this session.`);
    const unproven = picks.find((p) => p.model === model && (i.card.stats.find((s) => s.model === model && s.kind === p.kind)?.runs ?? 0) < MIN_RUNS);
    if (unproven) concerns.push(`${model} has fewer than ${MIN_RUNS} ${unproven.kind} runs here, so its record says little.`);
  }
  return { picks, total: typical !== null && high !== null ? { typical, high } : null, baseline, concerns };
}

// ── words ───────────────────────────────────────────────────────────────────

const day = (ms: number): string => new Date(ms).toISOString().slice(0, 10);
const minutes = (ms: number | null): string => (ms === null ? "-" : ms < 60_000 ? "<1 min" : `${Math.round(ms / 60_000)} min`);

/** The scorecard as markdown, for an orchestrating agent. `available` leaves out models nobody can pick now. */
export function renderScorecard(card: Scorecard, o: { available?: readonly string[] } = {}): string {
  const offered = o.available && o.available.length > 0 ? new Set(o.available) : null;
  const out = [
    "# Model scorecard",
    "",
    `Measured on this machine: ${card.runs} runs in the ${card.days} days to ${day(card.generatedAt)}. A run is one subagent, or one turn of a main session.`,
    "",
    "How to use it:",
    "- Call the `model_plan` tool with your subagent tasks: it applies these rows to the models on offer and prices the plan.",
    `- Fewer than ${MIN_RUNS} runs is an anecdote. Do not choose a model on it.`,
    "- Nobody assigned the work at random: a model given hard tasks looks worse than it is. Compare within one table only.",
    "- A failed check is often a test written first. Read the pass rate as rework, not as failure.",
    "- Nothing here shows whether an answer, a review or a design was right. Check what a cheaper explorer tells you before you build on it, and keep reviews and designs on the session's model unless the user says otherwise.",
    "- Cost per 100 calls is not cost per task: short runs have cheap calls, and a model may need more of them.",
    "- Dollars are API list prices of the tokens used. On a subscription they show relative use, not a bill.",
    "- Tell the user which models you will use and what it may cost before you start a plan with more than one.",
  ];
  const titles: Record<WorkKind, string> = { explore: "Explore (read, search, answer; no edits)", build: "Build (edits files)", review: "Review (reviewer agents)", design: "Design (planner and architect agents)" };
  for (const kind of WORK_KINDS) {
    const rows = card.stats.filter((s) => s.kind === kind && s.calls > 0 && s.runs >= 3 && (!offered || offered.has(s.model)));
    if (rows.length === 0) continue;
    out.push("", `## ${titles[kind]}`, "", "| Model | Runs | Own mistakes per 100 calls | Checks passed after a change | Ended by a provider error | Cost per 100 calls | Typical time |", "|---|---|---|---|---|---|---|");
    for (const s of rows) {
      const few = s.runs < MIN_RUNS ? " (too few)" : "";
      out.push(`| ${s.model} | ${s.runs}${few} | ${(100 * s.failed.model / s.calls).toFixed(1)} (at most ${(100 * faultHigh(s)).toFixed(1)}) | ${s.checks ? `${pct(s.passed / s.checks)} of ${s.checks}` : "-"} | ${s.providerErrors} | ${s.callCost === null ? "-" : usd(100 * s.callCost)} | ${minutes(s.msMedian)} |`);
    }
    const size = card.size[kind];
    if (size) out.push("", `A subagent run of this kind takes about ${size.typical} calls (9 in 10 under ${size.high}).`);
  }
  if (card.harness.length > 0) {
    out.push("", "## Failures no model caused", "", "Left out of the tables above. A large number here is a LUCID or environment problem to fix, not a reason to change model.", "", "| Cause | Calls | Models hit | Last seen |", "|---|---|---|---|");
    for (const h of card.harness.slice(0, 8)) out.push(`| ${h.label} | ${h.calls} | ${h.models} | ${day(h.last)} |`);
  }
  if (card.mixed > 0) out.push("", `${card.mixed} runs changed model part way and are not counted.`);
  return `${out.join("\n")}\n`;
}

/** The plan as the text the agent reads. */
export function renderPlan(plan: ModelPlan, o: { current: string; perCall: "on" | "eval" | "off"; offReason?: string; fullAuto: boolean; cardPath: string; card: Scorecard }): string {
  const out = [`Model plan (${o.card.runs} runs measured on this machine, ${o.card.days} days to ${day(o.card.generatedAt)}):`];
  for (const p of plan.picks) out.push(`- ${p.name} [${p.kind}]: ${p.model}${p.cost ? `, about ${usd(p.cost.typical)} (up to ${usd(p.cost.high)})${p.cost.source === "estimate" ? ", estimated from list price" : ""}` : ", cost unknown"}. Why: ${p.why}.`);
  if (plan.total) out.push(`Total: about ${usd(plan.total.typical)} (up to ${usd(plan.total.high)})${plan.baseline === null ? "" : `; all on ${o.current}: about ${usd(plan.baseline)}`}. API list prices; on a subscription this is relative use, not a bill.`);
  for (const c of plan.concerns) out.push(`COST OR FIT CONCERN: ${c}`);
  const changes = plan.picks.some((p) => p.model !== o.current);
  if (!changes) out.push("Every task stays on the session's model: spawn as usual, without a `model`.");
  else if (o.perCall === "on") out.push("To use it, put each `model` above on its item of the `task` call, exactly as written. If omp refuses one, leave `model` out and tell the user.");
  else if (o.perCall === "eval") out.push("Only eval agents may pick a model (Settings > Subagents). Use agent(..., model=...) in eval, or spawn without a `model`.");
  else out.push(`This is advice only: subagents may not pick their model${o.offReason ? ` (${o.offReason})` : ""}. The user can turn it on in Settings > Subagents > "Subagents may pick their model". Until then spawn without a \`model\`.`);
  if (changes || plan.concerns.length > 0) {
    out.push(plan.concerns.length === 0 ? "Tell the user the models and the total in one line, then go on."
      : o.fullAuto ? "The session is in full auto: tell the user the models, the total and each concern in a line or two, then go on without waiting."
      : "Before you spawn: tell the user the models, the total and each concern, and wait for their answer.");
  }
  out.push(`All figures: ${o.cardPath}`);
  return out.join("\n");
}

/** The models a subagent may be given when the user allows a choice: offered here, and with a record here. The most
 *  used come first and the list is short, because omp prints it in the task tool's description. */
export function grantableModels(card: Scorecard | null, offered: readonly string[], max = 8): string[] {
  if (!card) return [];
  const runs = new Map<string, number>();
  for (const s of card.stats) runs.set(s.model, (runs.get(s.model) ?? 0) + s.runs);
  const known = new Set(offered);
  return [...runs].filter(([m, n]) => n >= MIN_RUNS && known.has(m)).sort((a, b) => b[1] - a[1]).slice(0, max).map(([m]) => m);
}

/** Read a stored scorecard; null for anything that is not one. */
export function parseScorecard(text: string): Scorecard | null {
  try {
    const j = JSON.parse(text) as Partial<Scorecard> | null;
    return j?.v === 1 && Array.isArray(j.stats) && Array.isArray(j.harness) && typeof j.generatedAt === "number" && typeof j.days === "number" ? (j as Scorecard) : null;
  } catch { return null; }
}
