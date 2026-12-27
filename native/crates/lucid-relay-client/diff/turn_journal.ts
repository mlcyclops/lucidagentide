// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for turn_journal: seeded op scripts run on the original TS. A string written as
// { rep, n } is `rep` repeated n times on both sides, and a long output is recorded as its SHA-256.
import { createHash } from "node:crypto";
import { TurnJournal, boundTranscript, clip } from "../../../../desktop/collab/turn_journal.ts";

type Text = string | { rep: string; n: number };
const expand = (t: Text): string => (typeof t === "string" ? t : t.rep.repeat(t.n));

/** JSON with cut surrogate pairs shown as U+FFFD, which is what a Rust string holds. */
const wire = (v: unknown): string => JSON.stringify(v, (_k, x) => (typeof x === "string" ? x.toWellFormed() : x));
const seal = (v: unknown): string => {
  const s = wire(v);
  return s.length <= 600 ? s : `sha256:${createHash("sha256").update(s, "utf8").digest("hex")}`;
};

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  for (const [text, max] of [["", 0], ["abc", 3], ["abcd", 3], ["ab\u{1f600}", 4], ["ab\u{1f600}", 3], ["\u{1f600}\u{1f600}", 2], ["\u00e9\u00e9\u00e9", 2]] as const) {
    out.push({ fn: "clip", text, max, output: clip(text, max).toWellFormed() });
  }

  let seed = 5;
  const rand = (n: number) => {
    seed = (seed * 48271) % 2147483647;
    return seed % n;
  };
  const pick = <T>(list: T[]): T => list[rand(list.length)]!;
  const small: Text[] = ["", "a", "plan ", "hello\nworld", "\u{1f600}\u00e9", "q\"uote\\ \u0001\u001f\u007f\u2028\t\r\n\b\f"];
  const long: Text[] = [{ rep: "t", n: 3999 }, { rep: "t", n: 4001 }, { rep: "\u{1f600}", n: 2000 }, { rep: "\u00e9", n: 4000 }];
  const huge: Text[] = [{ rep: "c", n: 16384 }, { rep: "c", n: 16390 }, { rep: "d\n", n: 9000 }];
  const text = (): Text => (rand(6) === 0 ? pick(long) : pick(small));
  const codeText = (): Text => (rand(8) === 0 ? pick(huge) : pick(small));
  const ids = ["", "t1", "t2", "t3"];

  const event = (): Record<string, unknown> => {
    switch (rand(9)) {
      case 0: return { type: "token", text: text() };
      case 1: return { type: "thinking", text: text() };
      case 2: case 3: {
        const e: Record<string, unknown> = { type: "tool", name: pick(["edit", "write", "bash", "apply_patch", ""]), detail: pick<Text>([...small, { rep: "d", n: 1100 }]) };
        if (rand(4)) e.id = pick(ids);
        if (rand(3)) {
          const code: Record<string, unknown> = { path: pick(["a.ts", "", "src/\u00e9.rs"]) };
          for (const key of ["content", "oldText", "newText", "patch"]) if (rand(key === "patch" ? 6 : 3) === 0) code[key] = key === "patch" ? "[f#1]\n+a\n-b\n+c" : codeText();
          e.code = code;
        }
        if (rand(3) === 0) e.input = pick<Text>([...small, { rep: "i", n: 4100 }]);
        if (rand(3) === 0) e.intent = pick(["", "Fixing it"]);
        return e;
      }
      case 4: {
        const e: Record<string, unknown> = { type: "tool-meta", id: pick(ids), name: "x" };
        if (rand(3)) e.ok = rand(2) === 0;
        if (rand(2)) e.elapsedMs = pick([0, 42, 0.5, 1234.25, 9000000]);
        return e;
      }
      case 5: return { type: "block", tool: "bash", reason: pick(["secret", ""]), severity: pick(["high", ""]), findings: "" };
      case 6: return rand(2) ? { type: "done" } : { type: "done", text: pick<Text>(["", "final", { rep: "f", n: 4100 }]) };
      case 7: return rand(3) ? { type: "usage", used: 1, size: 2, cost: 0 } : { type: "no-response", model: "m" };
      default: return { type: "token", text: text() };
    }
  };

  const expandEvent = (e: Record<string, any>): any => {
    const x = { ...e };
    for (const key of ["text", "detail", "input"]) if (x[key] !== undefined) x[key] = expand(x[key]);
    if (x.code) x.code = Object.fromEntries(Object.entries(x.code).map(([k, v]) => [k, expand(v as Text)]));
    return x;
  };

  for (let script = 0; script < 30; script++) {
    const maxTurns = pick([undefined, 0, 1, 2, 5, 80]);
    const journal = new TurnJournal(maxTurns === undefined ? {} : { maxTurns });
    const ops: unknown[] = [];
    const steps = 6 + rand(30);
    for (let i = 0; i < steps; i++) {
      if (rand(5) === 0) {
        const op = { op: "user", text: text(), from: pick<string | null>([null, "", "bob"]) };
        ops.push({ ...op, output: journal.user(expand(op.text), op.from ?? undefined) });
      } else {
        const e = event();
        ops.push({ op: "fold", event: e, output: journal.fold(expandEvent(e)) });
      }
      if (rand(6) === 0) {
        const since = pick<number | null>([null, 0, 1, 3, 8, 100]);
        const r = journal.since(since ?? undefined);
        ops.push({ op: "since", since, output: { turns: seal(r.turns), complete: r.complete, last: journal.lastSettledSeq() } });
        ops.push({ op: "live", output: seal(journal.live()) });
      }
    }
    const turns = journal.since().turns;
    const full = wire(turns).length;
    // Budgets from "all fits" down to "nothing fits", including the exact edges. The port counts UTF-8
    // bytes, so the original runs with a `stringify` whose length is the byte length.
    const wellFormed = JSON.parse(wire(turns));
    const size = Buffer.byteLength(JSON.stringify(wellFormed));
    for (const budget of [size, size - 1, Math.floor(full * 0.8), Math.floor(full / 2), Math.floor(full / 5), 200, 2, 0]) {
      if (budget < 0) continue;
      const stringify = JSON.stringify;
      JSON.stringify = ((v: unknown) => ({ length: Buffer.byteLength(stringify(v)) })) as unknown as typeof JSON.stringify;
      let b: ReturnType<typeof boundTranscript>;
      try {
        b = boundTranscript(wellFormed, budget);
      } finally {
        JSON.stringify = stringify;
      }
      ops.push({ op: "bound", budget, output: { turns: seal(b.turns), trimmed: b.trimmed } });
    }
    out.push({ fn: "script", maxTurns: maxTurns ?? null, ops });
  }
  return out;
}
