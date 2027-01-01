// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// The document JSON and every refusal message, byte for byte. Ids are chosen already sorted, so the Rust
// port's sorted maps print in the order TypeScript keeps.
import { applyOps, createDoc, validateDoc, validateOps } from "../../../../harness/creator/design/doc.ts";
import type { DesignDoc, DesignOp } from "../../../../harness/creator/design/types.ts";

const base = { visible: true, locked: false, opacity: 1, blend: "normal", x: 0, y: 0, scale: 1, rotation: 0, anchorX: 0, anchorY: 0 };
const paint = { fill: "#FF0000", stroke: null, strokeWidth: 0, opacity: 1 };

/** One of everything, every optional field present somewhere. */
export const rich = {
  version: 1, id: "doc_rich", name: "Poster \u202Eé😀", width: 800, height: 600, background: "#FFffff80",
  layers: {
    a_raster: { ...base, id: "a_raster", name: "Back", kind: "raster", width: 800, height: 600, maskId: "m1", opacity: 0.5, blend: "color-dodge", x: -1.25, y: 1e-3,
      meta: { source: "decompose", label: "sky\u0007", labelSource: "model", confidence: 0.9, depth: 1, bbox: { x: 0, y: 0, w: 10.5, h: 4 }, area: 12345 } },
    b_group: { ...base, id: "b_group", name: "Group", kind: "group", children: ["c_child", "d_vector"], scale: 2.5, rotation: -90 },
    c_child: { ...base, id: "c_child", name: "Cat", kind: "raster", width: 100, height: 80, parentId: "b_group", meta: {} },
    d_vector: { ...base, id: "d_vector", name: "Shapes", kind: "vector", parentId: "b_group", shapes: [
      { id: "s1", kind: "path", paint: { ...paint, stroke: "#00ff0080", strokeWidth: 2.5, lineCap: "square", lineJoin: "bevel" },
        d: [{ c: "M", x: 1, y: 2 }, { c: "L", x: 3.5, y: -4 }, { c: "C", x1: 1, y1: 2, x2: 3, y2: 4, x: 5, y: 6 }, { c: "Q", x1: 7, y1: 8, x: 9, y: 10 }, { c: "Z", junk: 1 }] },
      { id: "s2", kind: "rect", paint, rect: { x: 1, y: 2, w: 30, h: 40 }, rx: 4, transform: [1, 0, 0, 1, 10.5, -3] },
      { id: "s3", kind: "ellipse", paint, rect: { x: 1, y: 2, w: 30, h: 40 } },
      { id: "s4", kind: "text", paint, text: { content: "hi\u200B there", size: 12.5, family: "serif" } },
    ] },
  },
  order: ["a_raster", "b_group"],
  masks: { m1: { id: "m1", x: -5, y: 7, width: 50, height: 40 } },
  hints: [{ id: "h1", maskId: "m1", label: "the cat", intent: "refine", strokes: [{ points: [{ x: 5, y: 5 }, { x: 6.5, y: 7, p: 0.25 }], radius: 10, hardness: 0.5, mode: "subtract" }], bbox: { x: 0, y: 0, w: 20, h: 20 }, area: 300, createdAt: 1700000000000 }],
  timeline: { fps: 29.97, durationMs: 3000, loop: false, tracks: [
    { layerId: "a_raster", prop: "x", keys: [{ t: 0, v: 0, ease: "linear" }, { t: 500.5, v: 100.5, ease: { cubic: [0.1, -2, 1, 3], extra: 1 } }, { t: 1000, v: 7, ease: "hold" }] },
    { layerId: "d_vector", prop: "opacity", keys: [{ t: 10, v: 0.5, ease: "ease-in-out" }] },
  ] },
};

type Path = (string | number)[];
function paths(v: unknown, at: Path, out: Path[]): Path[] {
  if (typeof v !== "object" || v === null) return out;
  for (const k of Array.isArray(v) ? v.keys() : Object.keys(v)) {
    out.push([...at, k]);
    paths((v as Record<string | number, unknown>)[k], [...at, k], out);
  }
  return out;
}

const junk: unknown[] = [null, true, -1, 0, 1.5, 70000, 1e16, "", "x", "#abc", "__proto__", "a".repeat(201), [], {}];

/** Sets (or, with no value, removes) the field at `path` in a copy of `doc`. */
function mutate(doc: unknown, path: Path, value?: { v: unknown }): unknown {
  const copy = JSON.parse(JSON.stringify(doc));
  let o = copy;
  for (const k of path.slice(0, -1)) o = o[k];
  const last = path[path.length - 1]!;
  if (value) o[last] = value.v;
  else if (Array.isArray(o)) o.splice(last as number, 1);
  else delete o[last];
  return copy;
}

const result = (raw: unknown): unknown => {
  const r = validateDoc(raw);
  if (!r.ok) return { error: r.error };
  const json = JSON.stringify(r.doc);
  return json === JSON.stringify(raw) ? { same: true } : { json };
};

/** A deterministic choice of junk for every field of the rich doc, plus each field removed. */
function mutations(): unknown[] {
  const out: unknown[] = [];
  paths(rich, [], []).forEach((path, i) => {
    out.push({ path, ...(result(mutate(rich, path)) as object) });
    for (let j = 0; j < 3; j++) {
      const value = junk[(i * 3 + j * 5) % junk.length];
      out.push({ path, value, ...(result(mutate(rich, path, { v: value })) as object) });
    }
  });
  return out;
}

const opBatches: unknown[] = [
  [{ op: "rename", id: "a", name: " n\u0000 ", extra: 1 }, { op: "visible", id: "a", value: false }, { op: "opacity", id: "a", value: 0.25 },
    { op: "blend", id: "a", value: "hue" }, { op: "reorder", id: "a", index: 512 }, { op: "move", id: "a", x: -1.5, y: 2 },
    { op: "transform", id: "a", scale: 2 }, { op: "transform", id: "a", rotation: -45.5 }, { op: "label", id: "a", label: "" }, { op: "delete", id: "a" },
    { op: "group", ids: ["a", "b"], name: "  " }, { op: "ungroup", id: "a" }, { op: "keyframe", id: "a", prop: "scale", t: 1, v: 2 },
    { op: "keyframe", id: "a", prop: "x", t: 0, v: 0, ease: { cubic: [0, 0, 1, 1] } }, { op: "clear-keyframes", id: "a" }, { op: "clear-keyframes", id: "a", prop: "y" },
    { op: "request", kind: "vectorize" }, { op: "request", kind: "segment-hint", target: "a", params: { alpha: 1.5, beta: true, gamma: "x\u0001y" } }],
  {}, null, [null], [{}], [{ op: 1 }], [{ op: "nope\u0000".padEnd(60, "x") }], [{ op: "fill" }], [{ op: "rename", id: "a", name: " " }], [{ op: "rename", id: "a b", name: "x" }],
  [{ op: "visible", id: "a", value: 1 }], [{ op: "opacity", id: "a", value: 2 }], [{ op: "blend", id: "a", value: "add" }], [{ op: "reorder", id: "a", index: 1.5 }],
  [{ op: "reorder", id: "a", index: 513 }], [{ op: "move", id: "a", x: 1e8, y: 0 }], [{ op: "transform", id: "a" }], [{ op: "transform", id: "a", scale: -1 }],
  [{ op: "label", id: "a", label: "x".repeat(201) }], [{ op: "group", ids: [], name: "g" }], [{ op: "group", ids: ["a", "a"], name: "g" }],
  [{ op: "keyframe", id: "a", prop: "z", t: 0, v: 0 }], [{ op: "keyframe", id: "a", prop: "x", t: -1, v: 0 }], [{ op: "keyframe", id: "a", prop: "x", t: 0, v: 0, ease: "bounce" }],
  [{ op: "clear-keyframes", id: "a", prop: null }], [{ op: "request", kind: "delete-all" }], [{ op: "request", kind: "matte", target: null }],
  [{ op: "request", kind: "matte", params: { constructor: 1 } }], [{ op: "request", kind: "matte", params: { "a b": 1 } }], [{ op: "request", kind: "matte", params: { a: null } }],
  [{ op: "request", kind: "matte", params: Object.fromEntries(Array.from({ length: 33 }, (_, i) => [`p${i}`, i])) }],
  Array.from({ length: 201 }, () => ({ op: "delete", id: "a" })),
];

/** Each batch runs on the rich doc; a locked copy of it covers the guards. */
const applies: [string, unknown[]][] = [
  ["user", [{ op: "rename", id: "a_raster", name: "Sky" }, { op: "visible", id: "c_child", value: false }, { op: "opacity", id: "d_vector", value: 0.1 },
    { op: "blend", id: "b_group", value: "multiply" }, { op: "move", id: "a_raster", x: 3, y: 4 }, { op: "transform", id: "a_raster", rotation: 12 }, { op: "label", id: "c_child", label: "cat" }]],
  ["agent", [{ op: "rename", id: "a_raster", name: "Sky" }, { op: "rename", id: "c_child", name: "Dog" }, { op: "label", id: "d_vector", label: "shapes" }]],
  ["user", [{ op: "reorder", id: "a_raster", index: 99 }, { op: "reorder", id: "d_vector", index: 0 }]],
  ["user", [{ op: "delete", id: "b_group" }]],
  ["user", [{ op: "delete", id: "d_vector" }, { op: "delete", id: "d_vector" }]],
  ["user", [{ op: "keyframe", id: "a_raster", prop: "x", t: 500.5, v: 1 }, { op: "keyframe", id: "a_raster", prop: "x", t: 1, v: 2, ease: "ease" },
    { op: "keyframe", id: "c_child", prop: "y", t: 3000, v: 2 }, { op: "keyframe", id: "c_child", prop: "y", t: 3000.5, v: 2 },
    { op: "keyframe", id: "c_child", prop: "scale", t: 0, v: -1 }, { op: "keyframe", id: "c_child", prop: "scale", t: 0, v: 1001 },
    { op: "keyframe", id: "c_child", prop: "rotation", t: 0, v: 36001 }, { op: "keyframe", id: "c_child", prop: "opacity", t: 0, v: 1.5 },
    { op: "clear-keyframes", id: "d_vector", prop: "x" }, { op: "clear-keyframes", id: "d_vector" }]],
  ["user", [{ op: "ungroup", id: "b_group" }]],
  ["user", [{ op: "transform", id: "b_group", scale: 1, rotation: 0 }, { op: "move", id: "b_group", x: 7, y: 9 }, { op: "opacity", id: "b_group", value: 0.5 },
    { op: "visible", id: "b_group", value: false }, { op: "keyframe", id: "c_child", prop: "x", t: 0, v: 1 }, { op: "keyframe", id: "c_child", prop: "opacity", t: 0, v: 1 },
    { op: "keyframe", id: "c_child", prop: "scale", t: 0, v: 3 }, { op: "keyframe", id: "b_group", prop: "x", t: 0, v: 1 }, { op: "ungroup", id: "b_group" },
    { op: "clear-keyframes", id: "b_group" }, { op: "ungroup", id: "b_group" }, { op: "ungroup", id: "c_child" }, { op: "ungroup", id: "nope" }]],
  ["user", [{ op: "group", ids: ["c_child", "a_raster"], name: "Mixed" }, { op: "group", ids: ["ghost"], name: "g" }]],
  ["agent", [{ op: "group", ids: ["b_group", "a_raster"], name: "All" }]],
  ["user", [{ op: "group", ids: ["d_vector"], name: "" }, { op: "group", ids: ["b_group"], name: "Outer" }]],
  ["agent", [{ op: "explode" }, { op: "paint", id: "a_raster" }, 3, null, { op: "request", kind: "upscale", target: "a_raster" }]],
  ["user", [{ op: "paint", id: "a_raster" }]],
];

const guarded: unknown[] = ["rename", "visible", "opacity", "blend", "move", "transform", "label", "reorder", "delete", "ungroup", "keyframe", "clear-keyframes"].flatMap((op) =>
  ["c_child", "b_group"].map((id) => ({ op, id, name: "n", value: op === "blend" ? "screen" : op === "visible" ? true : 1, x: 0, y: 0, scale: 1, label: "l", index: 0, prop: "x", t: 0, v: 0 })));

function applyCases(): unknown[] {
  const locked = JSON.parse(JSON.stringify(rich));
  locked.layers.c_child.locked = true;
  const lockedGroup = JSON.parse(JSON.stringify(rich));
  lockedGroup.layers.b_group.locked = true;
  const all: [unknown, string, unknown[]][] = applies.map(([actor, ops]) => [rich, actor, ops]);
  for (const doc of [locked, lockedGroup]) {
    for (const actor of ["user", "agent"]) {
      all.push([doc, actor, guarded]);
      all.push([doc, actor, [{ op: "delete", id: "b_group" }]]);
      all.push([doc, actor, [{ op: "group", ids: ["c_child"], name: "g" }]]);
    }
  }
  return all.map(([raw, actor, ops]) => {
    const v = validateDoc(raw);
    if (!v.ok) throw new Error(v.error);
    const r = applyOps(v.doc, ops as DesignOp[], actor as "user" | "agent");
    // New group ids are random: each becomes "@<name>".
    let json = JSON.stringify({ doc: r.doc, applied: r.applied, errors: r.errors, requests: r.requests });
    for (const [id, l] of Object.entries(r.doc.layers)) if (id.startsWith("group_")) json = json.split(id).join(`@${l.name}`);
    return { raw, actor, ops, output: json };
  });
}

export default function cases(): unknown {
  const created = [["", 1, 1, null], [" x\u0000 ", 10, 20, "RGB(1,2,3)"], ["n".repeat(300), 65535, 4096, "#ABCDEF00"], ["x", 0, 1, null], ["x", 1, 65536, null], ["x", 65535, 65535, null], ["x", 1, 1, "red"], ["x", 1, 1, ""]] as const;
  return {
    rich,
    base: result(rich),
    mutations: mutations(),
    ops: opBatches.map((input) => {
      const r = validateOps(input);
      return { input, output: r.ok ? { json: JSON.stringify(r.ops) } : { error: r.error } };
    }),
    apply: applyCases(),
    create: created.map(([name, width, height, background]) => {
      try {
        const doc: DesignDoc = createDoc(name, width, height, background);
        return { name, width, height, background, json: JSON.stringify({ ...doc, id: "@" }) };
      } catch (e) {
        return { name, width, height, background, error: (e as Error).message };
      }
    }),
  };
}
