// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/aos.ts.
// - runs: in = { lanes, ops }; a goal is set over `lanes` and the ops are applied in order. out = one record per op:
//   the goal and heartbeat after it, what it dispatched, and the refusal if any.
// - goal_input, verdict, parse_goal, clock: the pure readers and the wording.
import {
  addTask, aosLiveness, cancelTask, control, goalProgress, humanSeconds, newGoal, parseCheckVerdict, parseGoal, recoverTasks, setCriterion, setTaskCheck, spentUsd,
  taskTurnEnded, tick, validateGoalInput, validateTaskInput, type AosGoal, type AosHeartbeat, type AosLaneInput,
} from "../../../../desktop/aos.ts";
import { prng } from "./prng.ts";

const T0 = 1_000_000_000;
const VERDICTS = [
  "all good", '{"checks":[{"id":"k1","pass":true,"detail":"exit 0"}]}', 'x {"checks":[{"id":"k1","pass":true},{"id":"k2","pass":true}]} y', '{"checks":[{"id":"k1","pass":false,"detail":""}]}',
  '{"a":"}"} {"checks":[{"id":"k2","pass":true,"detail":7}]}', '{"checks":[{"id":"k1","pass":"true","detail":["a",null,{}]}]}', '{"checks":{}}{"checks":[]}', '{ broken {"checks":[{"id":"k1","pass":true,"detail":"🦀🦀"}]}',
  '{"checks":[null,1,"k1",{"id":"k1","pass":true,"detail":"' + "d".repeat(238) + '🦀tail"}]}', '{"checks":[{"id":"k1","pass":true,"detail":0},{"id":"k2","pass":false,"detail":false}]}',
];
const TEXTS = ["done", "  Fixed the scan.\n", "", "   ", "r".repeat(1999) + "🦀x", "it broke\u00a0"];
const CHECKS: unknown[] = [["$ bun test"], ["rows render"], ["$ make", "a  person\tlooks"], [" $ x ", "", "y"], ["$ a", "$ b"], [], ["$"], "x", [1], Array.from({ length: 11 }, () => "c"), ["c".repeat(301)]];

// Mostly idle agents a, b and c, so tasks get dispatched and finish; now and then one is busy, gone, dead or spendy.
function lanes(r: ReturnType<typeof prng>): AosLaneInput[] {
  return ["a", "b", "c"].filter(() => r.below(40) > 0).map((id) => ({
    id, name: `lane ${id}`, status: r.below(8) ? "awaiting-input" : r.pick(["working", "error", "stopped"]), busy: r.below(8) === 0,
    lastActivityAt: T0 + r.below(400_000), cost: r.below(10) ? r.pick([0, 0, 0.25, 0.5]) : r.pick([1, 2.25, -1, 9, 12]),
  }));
}

function run(seed: number): { in: unknown; out: unknown[] } {
  const r = prng(seed);
  const first = lanes(r);
  const input = { title: "ship it", criteria: ["tests pass", "notes written"], budget: { maxUsd: r.pick([10, 40, 500]), maxWallClockS: r.pick([600, 90_000, 2_592_000]) } };
  let goal: AosGoal | null = newGoal(input, "goal-1", first, T0);
  let hb: AosHeartbeat = { seq: 0, ts: 0, intervalS: 10, status: "running", lastTickMs: 0, consecutiveErrors: 0 };
  let now = T0;
  const ops: Record<string, unknown>[] = [];
  const out: unknown[] = [];
  let last = "";
  for (let step = 0; step < 36; step++) {
    now += r.pick([1, 1000, 10_000, 60_000]);
    const running = goal?.tasks.filter((t) => t.status === "running") ?? [];
    const taskId = goal?.tasks.length && r.below(5) ? r.pick(goal.tasks).id : "t-9";
    const kind = step < 3 ? "add" : r.pick(["tick", "tick", "tick", "tick", "add", "add", "add", "turn", "turn", "turn", "turn", "turn", "turn", "check", "check", "check", "cancelTask", "criterion", "control", "recover"]);
    const op: Record<string, unknown> = { kind, now };
    let dispatch: unknown[] = [];
    let error: string | null = null;
    if (kind === "tick") {
      op.lanes = lanes(r);
      const t = tick(goal, hb, op.lanes as AosLaneInput[], now);
      goal = t.goal; hb = t.heartbeat; dispatch = t.dispatch;
      out.push({ agents: t.agents, changed: t.changed });
    } else if (kind === "add") {
      op.raw = {
        title: r.pick(["fix", " two\n words ", "", "t".repeat(201)].slice(0, r.below(8) ? 2 : 4)), prompt: r.pick(["  do it  ", "do it", r.below(6) ? "x" : ""]), outputContract: r.pick(["a branch", r.below(6) ? "b" : " "]),
        checks: r.below(3) ? r.pick(CHECKS.slice(0, 5)) : r.pick(CHECKS), assignee: r.pick(["a", "b", "c", "a", "z"]), dependsOn: r.below(3) ? [] : r.many([...(goal?.tasks.map((t) => t.id) ?? []), "t-1", 3], 2),
      };
      const v = validateTaskInput(op.raw, goal, ["a", "b", "c"]);
      if (v.ok) goal = addTask(goal!, v.input, now); else error = v.error;
    } else if (kind === "turn") {
      const t = running.length && r.below(6) ? r.pick(running) : null;
      op.taskId = t?.id ?? taskId;
      op.turn = t?.turn && r.below(8) ? t.turn : r.pick(["work", "verify"]);
      op.ok = r.below(5) > 0;
      op.text = op.ok ? r.pick(op.turn === "verify" ? VERDICTS : TEXTS) : r.pick(["lane is stopped", "e".repeat(198) + "🦀z"]);
      if (goal) {
        const t2 = taskTurnEnded(goal, op.taskId as string, op.turn as "work" | "verify", op.ok ? { ok: true, text: op.text as string } : { ok: false, error: op.text as string }, now);
        goal = t2.goal; dispatch = t2.dispatch;
      }
    } else if (kind === "check") {
      const review = goal?.tasks.filter((t) => t.status === "needs_review") ?? [];
      op.taskId = review.length && r.below(5) ? r.pick(review).id : taskId;
      op.checkId = r.pick(["k1", "k2", "k9"]);
      op.passed = r.below(3) > 0;
      const c = setTaskCheck(goal, op.taskId as string, op.checkId as string, op.passed as boolean, now);
      if (c.ok) goal = c.goal; else error = c.error;
    } else if (kind === "cancelTask") {
      op.taskId = taskId;
      const c = cancelTask(goal, taskId, now);
      if (c.ok) goal = c.goal; else error = c.error;
    } else if (kind === "criterion") {
      op.id = r.pick(["c1", "c2", "c3"]); op.met = r.below(2) === 0;
      const c = setCriterion(goal, op.id as string, op.met as boolean, now);
      if (c.ok) goal = c.goal; else error = c.error;
    } else if (kind === "control") {
      op.action = r.pick(["pause", "resume", "resume", "cancel", "dismiss", "dismiss"]);
      if (op.action === "cancel" && r.below(6)) op.action = "resume";
      const c = control(goal, hb, op.action as "pause", now);
      if (c.ok) { goal = c.goal; hb = c.heartbeat; } else error = c.error;
    } else if (goal) {
      goal = recoverTasks(goal, now);
    }
    ops.push(op);
    const extra = kind === "tick" ? (out.pop() as object) : {};
    const snap = { goal, heartbeat: hb, agents: [], spentUsd: goal ? spentUsd(goal) : 0, elapsedS: goal ? Math.max(0, now - goal.createdAt) / 1000 : 0 };
    // The goal is recorded as the file would hold it, so the key order and number forms are checked too.
    // The file text is recorded when it changed: pretty at the first step (the format the engine writes), compact after.
    const text = goal ? (step === 0 ? JSON.stringify(goal, null, 2) : JSON.stringify(goal)) : "";
    out.push({ ...extra, file: text === last ? "same" : text, heartbeat: hb, dispatch, error, progress: goalProgress(snap) });
    last = text;
  }
  return { in: { lanes: first, budget: input.budget, ops }, out };
}

const GOAL_INPUTS: unknown[] = [null, 4, "x", [], {}];
function goalInputs(): unknown[] {
  const r = prng(23);
  const nums: unknown[] = [0, -1, 1, 5, 10_000, 10_001, 0.0001, 0.00013888, 720, 721, "5", " 2 ", "0x10", "1e3", "", "lots", null, true, false, [], [3], {}];
  const texts: unknown[] = ["t", "  a \n b\ufeff", "", " ", 7, null, "t".repeat(200), "t".repeat(201), "🦀".repeat(100), "🦀".repeat(101), "c".repeat(301)];
  const all = [...GOAL_INPUTS];
  for (let i = 0; i < 250; i++) {
    all.push({ title: r.below(3) ? "t" : r.pick(texts), criteria: r.below(3) ? ["c"] : r.below(5) ? r.many(texts, 4) : r.pick([Array.from({ length: 21 }, () => "c"), "c", null]), maxUsd: r.below(3) ? 5 : r.pick(nums), maxHours: r.below(3) ? 1 : r.pick(nums) });
  }
  return all;
}

const PARSE: string[] = ["", "x", "3", "null", "[]", "{}", "{\"id\":"];
function goalFiles(): string[] {
  const base = newGoal({ title: "g", criteria: ["c"], budget: { maxUsd: 1.5, maxWallClockS: 60 } }, "goal-9", [{ id: "a", name: "a", status: "working", busy: true, lastActivityAt: T0, cost: 0.1 }], T0);
  const v = validateTaskInput({ title: "t", prompt: "p", outputContract: "o", checks: ["$ x", "y"], assignee: "a", dependsOn: [] }, base, ["a"]);
  if (!v.ok) throw new Error(v.error);
  const whole = addTask(base, v.input, T0);
  const patches: [string[], unknown][] = [
    [["id"], 1], [["title"], null], [["status"], "draft"], [["criteria"], {}], [["criteria"], []], [["criteria", "0", "met"], 1], [["budget"], null], [["budget", "maxUsd"], -1],
    [["createdAt"], "1"], [["updatedAt"], null], [["blockedReason"], 4], [["spend"], null], [["spend"], { b: { last: 1, total: 2 }, c: { last: "1", total: 2 }, d: null }],
    [["tasks"], "x"], [["tasks", "0", "status"], "gone"], [["tasks", "0", "acceptance", "1", "kind"], "x"], [["tasks", "0", "acceptance"], {}], [["tasks", "0", "assignee"], 2],
  ];
  return [...PARSE, JSON.stringify(whole), ...patches.map(([path, value]) => {
    const o = structuredClone(whole) as unknown as Record<string, unknown>;
    let at: Record<string, unknown> = o;
    for (const k of path.slice(0, -1)) at = at[k] as Record<string, unknown>;
    at[path.at(-1)!] = value;
    return JSON.stringify(o);
  })];
}

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  return {
    runs: Array.from({ length: 14 }, (_, i) => run(101 + i * 7)),
    goal_input: goalInputs().map((i) => ({ in: i, out: validateGoalInput(i) })),
    verdict: VERDICTS.map((v) => ({ in: v, out: parseCheckVerdict(v, ["k1", "k2"]) })),
    parse_goal: goalFiles().map((t) => {
      const g = parseGoal(t);
      return { in: t, out: g ? JSON.stringify(g) : null };
    }),
    clock: [0, 1, 59.9, 60, 61, 3599, 3600, 3660, 86_399, 86_400, 90_000, 2_592_000, 1e9].map((s) => ({ in: s, out: [humanSeconds(s), aosLiveness(s * 1000, 10)] })),
  };
}
