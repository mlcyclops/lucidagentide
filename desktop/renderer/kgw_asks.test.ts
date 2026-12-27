// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG14 (ADR-0719): the world's agent asks, headless. The core is DOM-free, so a fake clock, a fake fleet and
// the real vizBus drive it: a lane ask from the poll names its lane; a main ask replayed from mainPending carries its
// options, reason and url; answers route to respondMain (the ask's own option ids) or fleetAnswer (once, session,
// deny); a failed answer keeps the ask with one error line; an ask past its time drops; stop undoes everything.

import { afterEach, describe, expect, test } from "bun:test";
import type { LaneAnswerView, LaneView } from "./bridge.ts";
import {
  asMain, createAsksCore, dangerNote, fmtLeft, hostOf, NOT_HERE_LANE, NOT_OFFERED, NO_EXPLANATION, planAnswer, shownIds,
  type KgwAskView, type KgwAsksCore, type KgwAsksDeps, type KgwFleetReply, type KgwMainPermission,
} from "./kgw_asks.ts";
import { ASK_CHANGED } from "../collab/fleet_status.ts";
import { vizBus } from "./viz_bus.ts";
import { HUB_ID, MAIN_ASK_MS, type VizApproval } from "./viz_model.ts";

/** Let the fake deps' promise chains settle (microtasks only, no wall-clock wait). */
async function flush(): Promise<void> {
  for (let i = 0; i < 12; i++) await Promise.resolve();
}

const lane = (id: string, name: string, pending?: { id?: string; summary: string; kind: string }): LaneView =>
  ({ id, name, model: "m-" + id, status: pending ? "needs-approval" : "working", ...(pending ? { pendingApproval: pending } : {}) }) as unknown as LaneView;

const OPTS = [
  { optionId: "allow_once", name: "Allow once", kind: "allow_once" },
  { optionId: "allow_always", name: "Always allow npm", kind: "allow_always" },
  { optionId: "reject_once", name: "Deny", kind: "reject_once" },
];
const mainAsk = (id: string, over: Partial<KgwMainPermission> = {}): KgwMainPermission =>
  ({ type: "permission", id, tool: "execute", detail: "npm test", options: OPTS, exec: true, program: "npm", reason: "run the tests", ...over });

interface Rig {
  core: KgwAsksCore;
  clock: { t: number };
  fleet: { reply: KgwFleetReply | null };
  main: KgwMainPermission[];
  calls: { respond: [string, string | null][]; fleet: [string, string, boolean, string | undefined][]; explain: string[]; arrive: [number, KgwAskView][] };
  answers: { fleet: LaneAnswerView | null; explain: { ok: boolean; text?: string } | null };
  changes: { n: number };
}

const rigs: Rig[] = [];
afterEach(() => { for (const r of rigs.splice(0)) r.core.stop(); });

function rig(lanes: LaneView[] = [], main: KgwMainPermission[] = []): Rig {
  const calls: Rig["calls"] = { respond: [], fleet: [], explain: [], arrive: [] };
  const r = {
    clock: { t: 1_000_000 },
    fleet: { reply: { lanes, masterModel: "hub-model" } as KgwFleetReply | null },
    main,
    calls,
    answers: { fleet: { ok: true } as LaneAnswerView | null, explain: { ok: true, text: "It runs the test suite." } as { ok: boolean; text?: string } | null },
    changes: { n: 0 },
  } as Omit<Rig, "core">;
  const d: Omit<KgwAsksDeps, "stage"> = {
    fleetStatus: async () => r.fleet.reply,
    fleetAnswer: async (id, askId, allow, scope) => { calls.fleet.push([id, askId, allow, scope]); return r.answers.fleet; },
    respondMain: (id, opt) => { calls.respond.push([id, opt]); },
    explainCommand: async (c) => { calls.explain.push(c); return r.answers.explain; },
    mainPending: () => r.main,
    onArrive: (n, v) => { calls.arrive.push([n, v]); },
    now: () => r.clock.t,
  };
  const full = { ...r, core: createAsksCore(d, () => { r.changes.n++; }) } as Rig;
  rigs.push(full);
  return full;
}

describe("pure helpers", () => {
  test("fmtLeft rounds up to m:ss and never goes negative", () => {
    expect(fmtLeft(299_100)).toBe("5:00");
    expect(fmtLeft(61_000)).toBe("1:01");
    expect(fmtLeft(9_000)).toBe("0:09");
    expect(fmtLeft(-5)).toBe("0:00");
  });
  test("hostOf reads a URL's host and refuses other text", () => {
    expect(hostOf("https://example.com:8443/a?b=1")).toBe("example.com:8443");
    expect(hostOf("npm test")).toBeNull();
    expect(hostOf("C:\\work\\a.txt")).toBeNull();
  });
  test("dangerNote follows the type, null when not flagged", () => {
    expect(dangerNote({ danger: false, type: "exec" })).toBeNull();
    expect(dangerNote({ danger: true, type: "exec" })).toBe("Review closely: runs on your machine");
    expect(dangerNote({ danger: true, type: "egress" })).toBe("Opens a site");
    expect(dangerNote({ danger: true, type: "file" })).toBe("Changes files");
  });
  test("shownIds: three, all when expanded, none when collapsed", () => {
    const ids = ["a", "b", "c", "d", "e"];
    expect(shownIds(ids, false, false)).toEqual(["a", "b", "c"]);
    expect(shownIds(ids, false, true)).toEqual(ids);
    expect(shownIds(ids, true, true)).toEqual([]);
  });
  test("asMain keeps what a Main permission carries and refuses the rest", () => {
    expect(asMain({ type: "token", text: "x" })).toBeNull();
    expect(asMain({ type: "permission" })).toBeNull();
    const m = asMain({ type: "permission", id: "p1", tool: "fetch", detail: "get", options: [{ optionId: "o", name: "Go" }, { name: "no id" }], url: "https://a.io/x", egress: true });
    expect(m).toEqual({ type: "permission", id: "p1", tool: "fetch", detail: "get", options: [{ optionId: "o", name: "Go" }], url: "https://a.io/x", egress: true });
  });
  test("planAnswer: main uses the ask's own option ids, a lane maps to allow and scope", () => {
    const main = { id: "p1", node: HUB_ID, from: HUB_ID, tool: "execute", summary: "npm test", type: "exec", danger: true, options: OPTS, createdAt: 0, expiresAt: 1 } satisfies VizApproval;
    expect(planAnswer(main, "once")).toEqual({ via: "main", optionId: "allow_once" });
    expect(planAnswer(main, "always")).toEqual({ via: "main", optionId: "allow_always" });
    expect(planAnswer(main, "deny")).toEqual({ via: "main", optionId: "reject_once" });
    const bare = { ...main, options: [{ optionId: "ok", name: "Go", kind: "allow_once" }] };
    expect(planAnswer(bare, "always")).toEqual({ via: "none", reason: NOT_OFFERED });
    expect(planAnswer(bare, "deny")).toEqual({ via: "main", optionId: null }); // fail-closed: null denies
    const ln = { ...main, node: "lane-a", from: "lane-a", options: null };
    expect(planAnswer(ln, "once")).toEqual({ via: "lane", laneId: "lane-a", allow: true, scope: "once" });
    expect(planAnswer(ln, "always")).toEqual({ via: "lane", laneId: "lane-a", allow: true, scope: "session" });
    expect(planAnswer(ln, "deny")).toEqual({ via: "lane", laneId: "lane-a", allow: false, scope: "once" });
  });
});

describe("sources", () => {
  test("a lane ask from the poll becomes a card naming the lane", async () => {
    const r = rig([lane("a1", "Refactor bot", { summary: "rm -rf build", kind: "execute" })]);
    r.core.start();
    await flush();
    const p = r.core.probe();
    expect(p.started).toBe(true);
    expect(p.count).toBe(1);
    expect(p.shown).toEqual([p.asks[0]!.id]);
    expect(p.asks[0]).toMatchObject({ agent: "Refactor bot", model: "m-a1", lane: true, type: "exec", tool: "execute", summary: "rm -rf build", danger: true, canAlways: true, busy: false, error: null });
    expect(p.asks[0]!.expiresIn).toBeGreaterThan(0);
  });

  test("a main ask replayed from mainPending shows with its options, reason, url and program", async () => {
    const r = rig([], [mainAsk("p1", { url: "https://example.com/x" })]);
    r.core.start();
    const p = r.core.probe(); // present before the first poll: replayed on start
    expect(p.count).toBe(1);
    expect(p.asks[0]).toMatchObject({ id: "p1", agent: "Main agent", lane: false, type: "exec", summary: "npm test", reason: "run the tests", url: "https://example.com/x", program: "npm", canAlways: true });
    expect(p.asks[0]!.expiresIn).toBe(MAIN_ASK_MS);
    await flush();
    expect(r.core.probe().asks[0]!.model).toBe("hub-model"); // the poll tells Main's model
  });

  test("Always allow is offered only when the main ask has that option", () => {
    const r = rig([], [mainAsk("p1", { options: [OPTS[0]!, OPTS[2]!] })]);
    r.core.start();
    expect(r.core.probe().asks[0]!.canAlways).toBe(false);
  });

  test("a main ask on the bus arrives with a ping; its resolved event removes it", async () => {
    const r = rig();
    r.core.start();
    await flush();
    vizBus.emit(HUB_ID, "chat", mainAsk("p2", { reason: "why not" }));
    expect(r.core.probe().count).toBe(1);
    expect(r.calls.arrive).toHaveLength(1);
    expect(r.calls.arrive[0]![0]).toBe(1);
    expect(r.calls.arrive[0]![1]).toMatchObject({ id: "p2", agent: "Main agent", reason: "why not" });
    vizBus.emit(HUB_ID, "chat", { type: "permission-resolved", id: "p2" });
    expect(r.core.probe().count).toBe(0);
  });

  test("asks open before the world did are not announced; a later lane ask is", async () => {
    const r = rig([lane("a1", "A", { summary: "make", kind: "execute" })], [mainAsk("p1")]);
    r.core.start();
    await flush();
    expect(r.core.probe().count).toBe(2);
    expect(r.calls.arrive).toHaveLength(0);
    r.fleet.reply = { lanes: [lane("a1", "A", { summary: "make", kind: "execute" }), lane("b2", "B", { summary: "curl x", kind: "fetch" })] };
    await r.core.poll();
    expect(r.calls.arrive).toHaveLength(1);
    expect(r.calls.arrive[0]![1]).toMatchObject({ agent: "B", type: "egress" });
    expect(r.core.probe().asks.map((a) => a.agent)).toEqual(["Main agent", "A", "B"]); // oldest first
  });

  test("more than three asks: three on screen, the rest behind + more", async () => {
    const lanes = ["a", "b", "c", "d"].map((n) => lane(n, n.toUpperCase(), { summary: "s" + n, kind: "execute" }));
    const r = rig(lanes);
    r.core.start();
    await flush();
    expect(r.core.probe().count).toBe(4);
    expect(r.core.probe().shown).toHaveLength(3);
    r.core.toggleMore();
    expect(r.core.probe().shown).toHaveLength(4);
    r.core.toggleCollapse();
    expect(r.core.probe()).toMatchObject({ collapsed: true, shown: [], count: 4 });
  });
});

describe("answers", () => {
  test("main once, always and deny send the ask's own option ids and the ask leaves", async () => {
    const r = rig([], [mainAsk("p1"), mainAsk("p2"), mainAsk("p3")]);
    r.core.start();
    expect(await r.core.answer("p1", "once")).toBe(true);
    expect(await r.core.answer("p2", "always")).toBe(true);
    expect(await r.core.answer("p3", "deny")).toBe(true);
    expect(r.calls.respond).toEqual([["p1", "allow_once"], ["p2", "allow_always"], ["p3", "reject_once"]]);
    expect(r.core.probe().count).toBe(0);
  });

  test("main deny without a reject option sends null; allow without the option is refused with an error", async () => {
    const bare = [{ optionId: "ok", name: "Go", kind: "allow_once" }];
    const r = rig([], [mainAsk("p1", { options: bare }), mainAsk("p2", { options: bare })]);
    r.core.start();
    expect(await r.core.answer("p1", "deny")).toBe(true);
    expect(r.calls.respond).toEqual([["p1", null]]);
    expect(await r.core.answer("p2", "always")).toBe(false);
    expect(r.calls.respond).toHaveLength(1);
    expect(r.core.probe().asks[0]).toMatchObject({ id: "p2", error: NOT_OFFERED, busy: false });
  });

  test("lane once, session and deny go through fleetAnswer", async () => {
    const lanes = ["a", "b", "c"].map((n) => lane(n, n, { id: "ask-" + n, summary: "s" + n, kind: "execute" }));
    const r = rig(lanes);
    r.core.start();
    await flush();
    const ids = r.core.probe().asks.map((a) => a.id);
    expect(await r.core.answer(ids[0]!, "once")).toBe(true);
    expect(await r.core.answer(ids[1]!, "always")).toBe(true);
    expect(await r.core.answer(ids[2]!, "deny")).toBe(true);
    expect(r.calls.fleet).toEqual([["a", "ask-a", true, "once"], ["b", "ask-b", true, "session"], ["c", "ask-c", false, "once"]]);
    expect(r.core.probe().count).toBe(0);
  });

  test("a failed answer keeps the ask with one error line, then it can be tried again", async () => {
    const r = rig([lane("a1", "A", { summary: "make", kind: "execute" })]);
    r.core.start();
    await flush();
    const id = r.core.probe().asks[0]!.id;
    r.answers.fleet = null;
    expect(await r.core.answer(id, "once")).toBe(false);
    expect(r.core.probe().asks[0]).toMatchObject({ id, error: NOT_HERE_LANE, busy: false });
    r.answers.fleet = { ok: false };
    expect(await r.core.answer(id, "once")).toBe(false);
    expect(r.core.probe().count).toBe(1);
    r.answers.fleet = { ok: true };
    expect(await r.core.answer(id, "once")).toBe(true);
    expect(r.core.probe().count).toBe(0);
    expect(r.calls.fleet).toHaveLength(3);
  });

  test("an answer to a request that has changed shows the new one, says so, and answers it only when asked again", async () => {
    const r = rig([lane("a1", "A", { id: "e1", summary: "make", kind: "execute" })]);
    r.core.start();
    await flush();
    r.answers.fleet = { ok: false, changed: true, pendingApproval: { id: "e2", summary: "make install", kind: "execute" } };
    expect(await r.core.answer(r.core.probe().asks[0]!.id, "once")).toBe(false);
    expect(r.core.probe().asks).toHaveLength(1);
    const shown = r.core.probe().asks[0]!;
    expect(shown).toMatchObject({ summary: "make install", error: ASK_CHANGED, busy: false });
    expect(r.calls.fleet).toEqual([["a1", "e1", true, "once"]]);
    r.answers.fleet = { ok: true };
    expect(await r.core.answer(shown.id, "deny")).toBe(true);
    expect(r.calls.fleet[1]).toEqual(["a1", "e2", false, "once"]);
  });

  test("an answer that gets the same request back leaves its card ready for the next answer", async () => {
    const r = rig([lane("a1", "A", { id: "e1", summary: "make", kind: "execute" })]);
    r.core.start();
    await flush();
    const id = r.core.probe().asks[0]!.id;
    r.answers.fleet = { ok: false, changed: true, pendingApproval: { id: "e1", summary: "make", kind: "execute" } };
    expect(await r.core.answer(id, "once")).toBe(false);
    expect(r.core.probe().asks[0]).toMatchObject({ id, error: ASK_CHANGED, busy: false });
    r.answers.fleet = { ok: true };
    expect(await r.core.answer(id, "once")).toBe(true);
    expect(r.calls.fleet).toEqual([["a1", "e1", true, "once"], ["a1", "e1", true, "once"]]);
  });

  test("buttons are disabled while an answer is in flight (a second answer is refused)", async () => {
    const r = rig([lane("a1", "A", { summary: "make", kind: "execute" })]);
    r.core.start();
    await flush();
    const id = r.core.probe().asks[0]!.id;
    const first = r.core.answer(id, "once");
    expect(r.core.probe().asks[0]!.busy).toBe(true);
    expect(await r.core.answer(id, "deny")).toBe(false);
    expect(await first).toBe(true);
    expect(r.calls.fleet).toHaveLength(1);
  });

  test("an unknown id, or a stopped stack, answers false", async () => {
    const r = rig([], [mainAsk("p1")]);
    r.core.start();
    expect(await r.core.answer("nope", "once")).toBe(false);
    r.core.stop();
    expect(await r.core.answer("p1", "once")).toBe(false);
    expect(r.calls.respond).toHaveLength(0);
  });
});

describe("time and lifecycle", () => {
  test("an ask past its time is dropped on the next tick", async () => {
    const r = rig([], [mainAsk("p1")]);
    r.core.start();
    await flush();
    r.clock.t += MAIN_ASK_MS - 1000;
    r.core.tick();
    expect(r.core.probe().count).toBe(1);
    expect(r.core.probe().asks[0]!.expiresIn).toBe(1000);
    r.clock.t += 1000;
    r.core.tick();
    expect(r.core.probe().count).toBe(0);
    expect(await r.core.answer("p1", "once")).toBe(false);
  });

  test("an ask the poll no longer reports leaves with it", async () => {
    const r = rig([lane("a1", "A", { summary: "make", kind: "execute" })]);
    r.core.start();
    await flush();
    expect(r.core.probe().count).toBe(1);
    r.clock.t += 10_000; // past the poll grace
    r.fleet.reply = { lanes: [lane("a1", "A")] };
    await r.core.poll();
    expect(r.core.probe().count).toBe(0);
  });

  test("a null poll reply is ignored", async () => {
    const r = rig([lane("a1", "A", { summary: "make", kind: "execute" })]);
    r.core.start();
    await flush();
    r.fleet.reply = null;
    await r.core.poll();
    expect(r.core.probe().count).toBe(1);
  });

  test("stop unsubscribes, drops the state and ignores a poll reply that arrives late", async () => {
    const lateLanes: LaneView[] = [lane("a1", "A", { summary: "make", kind: "execute" })];
    const { promise: gate, resolve: release } = Promise.withResolvers<KgwFleetReply | null>();
    const changes = { n: 0 };
    const core = createAsksCore({
      fleetStatus: () => gate, fleetAnswer: async () => null, respondMain: () => {}, explainCommand: async () => null,
      mainPending: () => [], now: () => 1_000_000,
    }, () => { changes.n++; });
    core.start();
    core.stop();
    release({ lanes: lateLanes });
    await flush();
    expect(core.probe()).toEqual({ started: false, collapsed: false, count: 0, shown: [], asks: [] });
    const before = changes.n;
    vizBus.emit(HUB_ID, "chat", mainAsk("p9"));
    expect(changes.n).toBe(before);
    expect(core.probe().count).toBe(0);
  });
});

describe("explain", () => {
  test("a command ask is explained once; the text is kept for the card", async () => {
    const r = rig([], [mainAsk("p1")]);
    r.core.start();
    const first = r.core.explain("p1");
    expect(r.core.explainState("p1")).toBe("busy");
    await r.core.explain("p1"); // a second press while busy sends nothing
    await first;
    await r.core.explain("p1"); // nor after the answer
    expect(r.calls.explain).toEqual(["npm test"]);
    expect(r.core.explainState("p1")).toBe("done");
    expect(r.core.probe().asks[0]!.explained).toBe("It runs the test suite.");
  });

  test("a failed explanation reads 'No explanation available'", async () => {
    const r = rig([], [mainAsk("p1")]);
    r.answers.explain = { ok: false };
    r.core.start();
    await r.core.explain("p1");
    expect(r.core.explainState("p1")).toBe("failed");
    expect(r.core.probe().asks[0]!.explained).toBe(NO_EXPLANATION);
  });

  test("only commands are explained", async () => {
    const r = rig([], [mainAsk("p1", { tool: "fetch", exec: false, egress: true, detail: "https://a.io" })]);
    r.core.start();
    await r.core.explain("p1");
    expect(r.calls.explain).toHaveLength(0);
    expect(r.core.explainState("p1")).toBe("idle");
  });
});
