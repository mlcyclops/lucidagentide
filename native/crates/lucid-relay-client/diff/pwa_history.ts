// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for pwa_history: serialize and parse on the original TS. A string written as
// { rep, n } is `rep` repeated n times on both sides, and a long output is recorded as its SHA-256.
import { createHash } from "node:crypto";
import { parseHistory, serializeHistory } from "../../../../desktop/collab/pwa_history.ts";

const NOW = 1_700_000_000_000;
const wire = (v: unknown): string => JSON.stringify(v, (_k, x) => (typeof x === "string" ? x.toWellFormed() : x));
const seal = (s: string | null): string | null =>
  s === null || s.length <= 600 ? s : `sha256:${createHash("sha256").update(s, "utf8").digest("hex")}`;
const expand = (v: any): any => {
  if (Array.isArray(v)) return v.map(expand);
  if (!v || typeof v !== "object") return v;
  if (typeof v.rep === "string") return v.rep.repeat(v.n);
  return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, expand(x)]));
};

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  let seed = 9;
  const rand = (n: number) => {
    seed = (seed * 48271) % 2147483647;
    return seed % n;
  };
  const pick = <T>(list: T[]): T => list[rand(list.length)]!;

  const item = (seq: number, size: number): any => {
    const big = { rep: pick(["x", "\u00e9", "\u{1f600}"]), n: size };
    switch (rand(8)) {
      case 0: return { kind: "user", seq, text: big };
      case 1: return { kind: "answer", seq, text: big, streaming: false };
      case 2: return { kind: "tool", seq, name: "write", detail: "f", code: { path: "p.ts", content: big }, add: 1, del: 0 };
      case 3: return { code: { path: "p.ts", oldText: big, newText: big }, kind: "tool", seq, name: "edit", detail: "f", ok: true, elapsedMs: 1.5 };
      case 4: return { kind: "tool", seq, name: "edit", detail: big, code: { path: "only.ts" } };
      case 5: return { kind: "tool", seq, name: "edit", detail: "f", code: { content: big, patch: "p" } };
      case 6: return pick([{ kind: "preview", seq, image: big }, { kind: "fleet-lanes", seq, lanes: [] }, { kind: "processes", seq }, { kind: "note", text: big }, { kind: "note", seq: "1", text: "s" }, "text", [1]]);
      default: return { kind: "thinking", seq, text: big };
    }
  };

  const posture = [{ cui: false, lockdown: false }, { cui: false }, { cui: true }, {}, null, { cui: "false" }, { lockdown: false }];
  const serialize = (roomId: string, items: any[], since: number, p: any) => {
    const realNow = Date.now;
    Date.now = () => NOW;
    try {
      return serializeHistory(roomId, expand(items), since, p);
    } finally {
      Date.now = realNow;
    }
  };
  for (let i = 0; i < 40; i++) {
    const count = pick([0, 1, 3, 9, 30]);
    const size = i < 28 ? pick([0, 5, 200]) : pick([20_000, 60_000, 200_000]);
    const items = Array.from({ length: count }, (_, k) => item(k + 1, size));
    const since = pick([count, count - 2, count + 5, 2.5, 0, -1]);
    const p = i < 28 ? pick(posture) : posture[0];
    const roomId = pick(["room-abc", "r\"oom\\", ""]);
    const usedRoom = i < 28 ? roomId : "room-abc";
    out.push({ fn: "serialize", roomId: usedRoom, items, since, posture: p, now: NOW, output: seal(serialize(usedRoom, items, since, p)) });
  }
  // Exactly at, one under and one over the byte cap.
  const overhead = serialize("r", [{ kind: "note", seq: 1, text: "" }], 1, { cui: false })!.length;
  for (const delta of [-1, 0, 1]) {
    const items = [{ kind: "note", seq: 1, text: { rep: "x", n: 1024 * 1024 - overhead + delta } }];
    out.push({ fn: "serialize", roomId: "r", items, since: 1, posture: { cui: false }, now: NOW, output: seal(serialize("r", items, 1, { cui: false })) });
  }

  const env = (items: string, since = "3", v = "1", room = '"room-abc"') => `{"v":${v},"roomId":${room},"since":${since},"items":${items}}`;
  const raws = [
    "", "null", "[]", "1", "{}", "{not", env("[]"), env("[]", "0"), env("[]", "-1"), env("[]", '"3"'), env("[]", "1e400"), env("[]", "2.5"),
    env("[]", "3", "2"), env("[]", "3", "1.0"), env("[]", "3", '"1"'), env("[]", "3", "1", '"other"'), env("{}"), env("null"),
    env('[{"kind":"user","seq":1,"text":"a"},{"kind":"user","seq":4,"text":"late"},{"kind":"user","seq":3,"text":"edge"},{"kind":"user","seq":1e400,"text":"inf"},{"kind":"user","seq":-1e400,"text":"neg"}]'),
    env('[{"kind":"user","seq":1,"text":"a","text":2},{"kind":"user","seq":1,"text":2,"text":"b"},{"text":"c","kind":"nope","kind":"note","seq":0.5}]'),
    env('[{"kind":"constructor","seq":1},{"kind":"toString","seq":1},{"kind":7,"seq":1},{"seq":1},[],null,1,"s",{}]'),
    env('[{"kind":"tool","seq":1,"name":"n","detail":"d"},{"kind":"tool","seq":1,"name":"n","detail":"d","code":null},{"kind":"tool","seq":1,"name":"n","detail":"d","code":[]},{"kind":"tool","seq":1,"name":"n","detail":"d","code":{"path":1}},{"kind":"tool","seq":1,"name":"n","detail":"d","code":{"path":"p","x":[1.5,true,null]}},{"kind":"tool","seq":1,"name":"n"},{"kind":"tool","seq":1,"detail":"d"}]'),
    env('[{"kind":"subagent","seq":1,"agent":"a","title":"t","count":2},{"kind":"subagent","seq":1,"agent":"a","title":"t","count":1e400},{"kind":"subagent","seq":1,"agent":"a","title":"t","count":"2"},{"kind":"block","seq":2,"reason":"r","severity":"s"},{"kind":"block","seq":2,"reason":"r"},{"kind":"lane-error","seq":2,"message":"m"},{"kind":"lane-error","seq":2},{"kind":"thinking","seq":2,"text":"t"},{"kind":"answer","seq":2,"text":null}]'),
    env('[{"kind":"user","seq":1,"text":"a\\ud800b\\ud83d\\ude00\\u0000"}]'),
    "\ufeff" + env("[]"), "  " + env("[]") + "\n", env("[]") + "x",
  ];
  for (const raw of raws) {
    for (const roomId of ["room-abc", ...(raw.includes('"other"') ? ["other"] : [])]) {
      const got = parseHistory(raw, roomId);
      out.push({ fn: "parse", raw, roomId, output: got === null ? null : wire({ items: got.items, since: got.since }) });
    }
  }
  return out;
}
