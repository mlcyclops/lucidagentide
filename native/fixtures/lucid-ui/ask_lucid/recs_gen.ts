// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//
// Golden fixtures for the Rust Ask Lucid suggestions (native/crates/lucid-ui/src/areas/ask_lucid/recs.rs).
// Every output is the real desktop/renderer/lucid_recs.ts run on the inputs below.
// Run from the repo root: bun native/fixtures/lucid-ui/ask_lucid/recs_gen.ts > native/fixtures/lucid-ui/ask_lucid/recs_golden.json

import * as R from "../../../../desktop/renderer/lucid_recs.ts";

type Sig = R.RecSignals;
const empty: Sig = { surfaces: [], previewTitle: null, lanes: [], orbit: null, sessionTitle: "", streaming: false, otherSessions: 0, knowledge: false };
const busy: Sig = {
  surfaces: [
    { kind: "Title bar", title: "" },
    { kind: "Dialog", title: "Connect a provider" },
    { kind: "Settings", title: "Settings" },
    { kind: "Fleet grid", title: "Agents  and   lanes" },
  ],
  previewTitle: "index.html",
  lanes: [
    { name: "api", status: "waiting for approval", waiting: true },
    { name: "Builder Ü", status: "Error: exited", waiting: false },
    { name: "tests", status: "working", waiting: false },
    { name: "docs", status: "Running", waiting: false },
    { name: "idle one", status: "idle", waiting: false },
  ],
  orbit: { title: "Ship the release", status: "active", blocked: false, tasks: 3 },
  sessionTitle: "Port the dock",
  streaming: false,
  otherSessions: 2,
  knowledge: true,
};
const streaming: Sig = { ...empty, lanes: [{ name: "solo", status: "busy", waiting: false }], orbit: { title: "Blocked goal", status: "blocked", blocked: true, tasks: 0 }, streaming: true, sessionTitle: "ignored while streaming", knowledge: true };
const knowledgeOnly: Sig = { ...empty, knowledge: true, surfaces: [{ kind: "Chat", title: "" }, { kind: "Panel with a very long name that will need to be cut short", title: "x" }] };
const dupLanes: Sig = { ...empty, lanes: [{ name: "twin", status: "dead", waiting: false }, { name: "twin", status: "stuck", waiting: false }, { name: "x", status: "fail", waiting: false }, { name: "y", status: "failed", waiting: false }] };
const signals: Record<string, Sig> = { empty, busy, streaming, knowledgeOnly, dupLanes };

const mem = (m: Partial<R.RecMemory>): R.RecMemory => ({ ...R.NO_MEMORY, ...m });
const memories: Record<string, R.RecMemory> = {
  fresh: R.NO_MEMORY,
  close: mem({ misses: 1, missedIds: ["approval:api", "screen:dialog-connect-a-provider"] }),
  lost: mem({ misses: 3, weights: { approval: 0.4, failure: 1.6 } }),
  tuned: mem({ weights: { orbit: 1.6, session: 1.5, approval: 0.5 } }),
};
const fallback: R.Rec[] = [
  { id: "feature:orbit", kind: "feature", label: "Try: Fleet Orbit", question: "What is Fleet Orbit for?" },
  { id: "feature:kg", kind: "feature", label: "Try: Knowledge graph", question: "How do I use the knowledge graph?" },
];
const trail = ["Settings", "Fleet grid", "Usage", "Usage", "Fleet grid", "Usage"];

const candidates: unknown[] = [];
for (const [name, sig] of Object.entries(signals)) for (const close of [false, true]) candidates.push({ sig: name, close, out: R.candidates(sig, close) });

const rank: unknown[] = [];
for (const [s, sig] of Object.entries(signals)) {
  for (const [m, memory] of Object.entries(memories)) {
    for (const [o, opts] of Object.entries({ none: {}, fallback: { fallback }, trail: { trail, fallback }, max5: { max: 5, trail } } as Record<string, R.RankOptions>)) {
      rank.push({ sig: s, memory: m, opts: o, out: R.rank(sig, memory, opts) });
    }
  }
}

const shown = R.rank(busy, R.NO_MEMORY);
const steps: unknown[] = [];
let m: R.RecMemory = R.NO_MEMORY;
const step = (op: string, next: R.RecMemory): void => { m = next; steps.push({ op, memory: m, follow: R.followMode(m) }); };
step("miss", R.noteMiss(m, shown));
step("miss", R.noteMiss(m, R.rank(busy, m)));
step("miss_empty", R.noteMiss(m, []));
step("own", R.noteOwnQuestion(m));
step("own_again", R.noteOwnQuestion(m));
for (let i = 0; i < 4; i++) step("miss", R.noteMiss(m, R.rank(busy, m, { fallback })));
step("used", R.noteUsed(m, shown[0]!));
for (let i = 0; i < 12; i++) step("used", R.noteUsed(m, shown[1]!));
for (let i = 0; i < 60; i++) step("miss", R.noteMiss(m, [{ id: `x:${i}`, kind: "orbit", label: "", question: "" }]));

const parse = [
  null, "", "not json", "[]", "42", '{"weights":null}',
  '{"weights":{"approval":9,"failure":0.1,"screen":1.25,"bogus":1,"orbit":"1"},"misses":2.5,"missedIds":["a",1,"b"]}',
  '{"misses":-3}', '{"misses":99}', '{"misses":1.49}', '{"misses":-0.5}',
  JSON.stringify({ missedIds: Array.from({ length: 45 }, (_, i) => `id${i}`) }),
  '{"weights":{"lane":1e400},"misses":1}',
].map((text) => ({ text, out: R.parseMemory(text) }));

const push = [
  { trail: [], kind: "Settings" }, { trail: ["a"], kind: "" }, { trail: ["a"], kind: "Chat" },
  { trail: Array.from({ length: 12 }, (_, i) => `s${i}`), kind: "new" },
].map((c) => ({ ...c, out: R.pushTrail(c.trail, c.kind) }));
const trailRecs = [
  { trail, open: [] }, { trail, open: [{ kind: "Usage", title: "" }] }, { trail: ["A", "B"], open: [] },
  { trail: ["A", "B", "B", "A"], open: [] }, { trail: [], open: [] },
].map((c) => ({ ...c, out: R.trailRec(c.trail, c.open) }));

const followups = R.followupRecs(["Why did lane tests fail?", "What should builder do next, and in which order should the three of them run? Tell me all of it now"]);

console.log(JSON.stringify({ limits: R.REC_LIMITS, base: R.BASE_PRIORITY, weight: R.WEIGHT, key: R.REC_MEMORY_KEY, signals, memories, fallback, trail, candidates, rank, steps, shown, parse, push, trailRecs, followups }, null, 1));
