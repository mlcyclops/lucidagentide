// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/attention.ts and desktop/attention_center.ts.
// - transitions: in = a run of looks; out = per look the events and the kept snapshot.
// - prefs: in = a stored value; out = serializeAttentionPrefs(parseAttentionPrefs(in)).
// - wording: in = [kind, name, ageSeconds]; out = text and age.
// - inbox: in = [file text, max]; out = parseAttentionInbox.
// - center: in = a saved file and a run of operations; out = the file text after each.
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  attentionAge, attentionText, attentionTransitions, EMPTY_ATTENTION, parseAttentionPrefs, serializeAttentionPrefs,
  type AttentionKind, type AttentionLane,
} from "../../../../desktop/attention.ts";
import { AttentionCenter, parseAttentionInbox } from "../../../../desktop/attention_center.ts";
import { prng, type Prng } from "./prng.ts";

const STATUSES = ["starting", "working", "needs-approval", "awaiting-input", "done", "error", "stopped", "likely-stuck", "odd"];
const NAMES = ["Intake", "An agent", "q\"\\\n\u0001\u007f\u2028é🦀", "x".repeat(198) + "🦀tail", ""];
const KINDS: AttentionKind[] = ["needs-input", "needs-approval", "stuck", "done", "failed"];

function lanes(r: Prng): AttentionLane[] {
  return ["a", "b", "c"].filter(() => r.below(4) > 0).map((id) => {
    const lane: AttentionLane = { id, name: r.pick(NAMES), status: r.pick(STATUSES), turns: r.below(3) };
    if (r.below(2)) lane.createdAt = 900 + r.below(200);
    if (r.below(4) === 0) lane.progress = { liveness: { state: r.pick(["stuck", "working"]) } };
    if (r.below(6) === 0) lane.stuck = true;
    return lane;
  });
}

function transitions(seed: number): { in: unknown; out: unknown } {
  const r = prng(seed);
  const baselineBefore = r.below(2) ? 1000 : null;
  const looks = Array.from({ length: 2 + r.below(10) }, () => lanes(r));
  let snap = EMPTY_ATTENTION;
  const out = looks.map((l, i) => {
    const { events, next } = attentionTransitions(snap, l, 1000 + i, baselineBefore === null ? {} : { baselineBefore });
    snap = next;
    return { events, lanes: [...next.lanes].map(([id, v]) => [id, v.status, v.turns]).sort(), stuck: [...next.stuck].sort() };
  });
  return { in: { baselineBefore, looks }, out };
}

const PREFS: unknown[] = [
  null, 7, true, "", "{", "[]", "null", "{}", [], {}, { enabled: false }, { sound: true }, { enabled: "no", sound: 1 },
  { kinds: { done: false, stuck: false, "needs-input": 0, "needs-approval": "x" } }, { kinds: [] }, { kinds: null },
  '{"enabled":false,"kinds":{"done":false},"extra":1}', '{"sound":true,"note":"\\ud800"}',
];

const item = (r: Prng): unknown => r.pick([
  null, "junk", [], {},
  {
    lane_id: r.pick(["a", "b", "c", "", "x".repeat(200), "x".repeat(201), 7]),
    lane_name: r.pick([...NAMES, null]),
    kind: r.pick([...KINDS, "toString", "exploded"]),
    at: r.pick([0, 12.5, -1, 1_790_000_000_000, "5", null]),
    notify: r.pick([true, false, true, 1]),
    seq: r.pick([1, 2, 3, 9, 9007199254740991, 9007199254740992, 0, -1, 1.5, "1"]),
  },
]);

function inbox(seed: number): { in: unknown; out: unknown } {
  const r = prng(seed);
  const doc: Record<string, unknown> = {
    v: r.pick([1, 1, 1, 2, "1"]),
    epoch: r.pick(["e-1", "abc", "BAD", "", "x".repeat(40), "x".repeat(41), "a\n", 3]),
    items: r.below(8) ? Array.from({ length: r.below(10) }, () => item(r)) : r.pick<unknown>([{}, null, "x"]),
  };
  if (r.below(3)) doc.seq = r.pick<unknown>([0, 5, 100, 2.5, -3, "7", 9007199254740991]);
  const text = r.below(12) === 0 ? r.pick(["", "{", "null", "[1]", "\ufeff{}", '{"v":1}']) : JSON.stringify(doc);
  const max = r.pick([1, 3, 50]);
  return { in: [text, max], out: parseAttentionInbox(text, max) };
}

type Op = { observe: AttentionLane[] } | { fleetLoaded: string[] } | { ack: string | null };

function center(seed: number): { in: unknown; out: unknown } {
  const r = prng(seed);
  const restored = r.below(2)
    ? [{ lane_id: "a", lane_name: "A", kind: "done", at: 5, notify: true, seq: 4 }, { lane_id: "z", lane_name: "Z", kind: "stuck", at: 6, notify: true, seq: 7 }]
    : [];
  const saved = JSON.stringify({ v: 1, epoch: "fixed-epoch", seq: restored.length ? 7 : 0, items: restored });
  const max = r.pick([2, 50]);
  const ops: Op[] = Array.from({ length: 2 + r.below(12) }, (): Op => {
    const which = r.below(8);
    if (which === 0) return { fleetLoaded: ["a", "b", "c", "z"].filter(() => r.below(2)) };
    if (which === 1) return { ack: r.pick([null, "a", "b", "z"]) };
    return { observe: lanes(r) };
  });
  const dir = mkdtempSync(join(tmpdir(), "lucid-attn-diff-"));
  try {
    const file = join(dir, "attention-inbox.json");
    writeFileSync(file, saved);
    let now = 1000;
    const c = new AttentionCenter({ file, max, now: () => now });
    const out = ops.map((op) => {
      now += 1;
      let ended = 0;
      if ("observe" in op) c.observe(op.observe);
      else if ("fleetLoaded" in op) c.fleetLoaded(op.fleetLoaded.map((id) => ({ id })));
      else ended = c.ack(op.ack ?? undefined);
      return { ended, file: readFileSync(file, "utf8") };
    });
    return { in: { saved, max, ops }, out };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  const many = (n: number, f: (seed: number) => { in: unknown; out: unknown }) => Array.from({ length: n }, (_, i) => f(i + 1));
  return {
    transitions: many(200, transitions),
    prefs: PREFS.map((raw) => ({ in: raw, out: serializeAttentionPrefs(parseAttentionPrefs(raw)) })),
    wording: KINDS.flatMap((kind) => ["Intake", "An agent", ""].map((name, i) => {
      const age = [0, 44.4, 44.5, 89, 90, 3569, 3570, 84_569, 84_570, 400_000, -5][(KINDS.indexOf(kind) * 3 + i) % 11]!;
      const text = attentionText({ lane_id: "a", lane_name: name, kind, at: 0, notify: true });
      return { in: [kind, name, age], out: { ...text, age: attentionAge(1_000_000_000 - age * 1000, 1_000_000_000) } };
    })),
    inbox: many(400, inbox),
    center: many(80, center),
  };
}
