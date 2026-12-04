// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { FRAME_RATIO, layoutSpec, wrapText, type Layout } from "./layout.ts";
import { flatten, mulberry32 } from "./rough.ts";
import { normalizeSpec, type SketchSpec } from "./spec.ts";

const SHAPES = ["rect", "ellipse", "diamond", "cylinder", "note"];

/** A random graph: up to 24 nodes, edges between random pairs (so cycles, back edges and skip edges are common). */
function randomSpec(seed: number): SketchSpec {
  const rnd = mulberry32(seed);
  const n = 3 + Math.floor(rnd() * 22);
  const nodes = Array.from({ length: n }, (_, i) => ({
    id: `n${i}`,
    title: `Node ${i} ${"word ".repeat(Math.floor(rnd() * 4))}`.trim(),
    subtitle: rnd() < 0.5 ? "some detail text" : "",
    shape: SHAPES[Math.floor(rnd() * SHAPES.length)],
  }));
  const edges = Array.from({ length: Math.floor(n * (0.8 + rnd() * 1.4)) }, () => ({
    from: `n${Math.floor(rnd() * n)}`,
    to: `n${Math.floor(rnd() * n)}`,
    label: rnd() < 0.25 ? "label" : "",
  }));
  const zones: { id: string; label: string; nodes: string[] }[] = [];
  if (rnd() < 0.5) {
    const taken = new Set<number>();
    for (let z = 0; z < 1 + Math.floor(rnd() * 2); z++) {
      const members: string[] = [];
      for (let i = 0; i < n; i++) {
        if (!taken.has(i) && rnd() < 0.3) {
          taken.add(i);
          members.push(`n${i}`);
        }
      }
      if (members.length) zones.push({ id: `z${z}`, label: `Zone ${z}`, nodes: members });
    }
  }
  return normalizeSpec({ nodes, edges, zones }).spec;
}

interface Box { x: number; y: number; w: number; h: number }
const overlaps = (a: Box, b: Box): boolean => a.x < b.x + b.w - 0.01 && b.x < a.x + a.w - 0.01 && a.y < b.y + b.h - 0.01 && b.y < a.y + a.h - 0.01;
const inside = (inner: Box, outer: Box): boolean =>
  inner.x >= outer.x - 0.01 && inner.y >= outer.y - 0.01 && inner.x + inner.w <= outer.x + outer.w + 0.01 && inner.y + inner.h <= outer.y + outer.h + 0.01;
const strictlyInside = (p: { x: number; y: number }, b: Box): boolean => p.x > b.x && p.x < b.x + b.w && p.y > b.y && p.y < b.y + b.h;

function chain(n: number): SketchSpec {
  return normalizeSpec({
    nodes: Array.from({ length: n }, (_, i) => ({ id: `n${i}` })),
    edges: Array.from({ length: n - 1 }, (_, i) => ({ from: `n${i}`, to: `n${i + 1}` })),
  }).spec;
}

const score = (l: Layout): number => Math.abs(Math.log(l.contentW / l.contentH / FRAME_RATIO));

describe("layoutSpec", () => {
  test("same spec, same coordinates", () => {
    for (const seed of [1, 2, 3]) {
      const spec = randomSpec(seed);
      expect(JSON.stringify(layoutSpec(spec))).toBe(JSON.stringify(layoutSpec(spec)));
    }
  });

  test("no node overlap, zones hold exactly their members, no edge crosses a node (50 random graphs)", () => {
    const problems: string[] = [];
    let backEdges = 0;
    let withZones = 0;
    for (let seed = 1; seed <= 50; seed++) {
      const spec = randomSpec(seed);
      const L = layoutSpec(spec);
      const tag = `seed ${seed}`;
      if (L.nodes.length !== spec.nodes.length) problems.push(`${tag}: node count`);

      for (let i = 0; i < L.nodes.length; i++) {
        for (let j = i + 1; j < L.nodes.length; j++) {
          if (overlaps(L.nodes[i]!, L.nodes[j]!)) problems.push(`${tag}: ${L.nodes[i]!.id} overlaps ${L.nodes[j]!.id}`);
        }
      }
      for (const n of L.nodes) {
        if (!inside(n, { x: 0, y: 0, w: L.contentW, h: L.contentH })) problems.push(`${tag}: ${n.id} outside the content box`);
      }

      if (L.zones.length) withZones++;
      for (const z of L.zones) {
        for (const n of L.nodes) {
          const member = z.zone.nodes.includes(n.id);
          if (member && !inside(n, z)) problems.push(`${tag}: ${n.id} outside zone ${z.id}`);
          if (!member && overlaps(n, z)) problems.push(`${tag}: ${n.id} intrudes on zone ${z.id}`);
        }
      }
      for (let i = 0; i < L.zones.length; i++) {
        for (let j = i + 1; j < L.zones.length; j++) {
          if (overlaps(L.zones[i]!, L.zones[j]!)) problems.push(`${tag}: zones ${L.zones[i]!.id} and ${L.zones[j]!.id} overlap`);
        }
      }

      for (const e of L.edges) {
        if (e.kind === "back") backEdges++;
        const samples = flatten(e.path, 6);
        for (const n of L.nodes) {
          if (n.id === e.from || n.id === e.to) continue;
          if (samples.some((p) => strictlyInside(p, n))) problems.push(`${tag}: edge ${e.from}->${e.to} (${e.kind}) crosses ${n.id}`);
        }
      }
    }
    expect(problems).toEqual([]);
    expect(backEdges).toBeGreaterThan(0);
    expect(withZones).toBeGreaterThan(5);
  });

  test("a feedback edge is routed around, never straight through the nodes in between", () => {
    const spec = normalizeSpec({
      nodes: ["a", "b", "c", "d"].map((id) => ({ id })),
      edges: [{ from: "a", to: "b" }, { from: "b", to: "c" }, { from: "c", to: "d" }, { from: "d", to: "a", label: "retry" }],
    }).spec;
    const L = layoutSpec(spec, { direction: "LR" });
    const back = L.edges.find((e) => e.from === "d")!;
    expect(back.kind).toBe("back");
    expect(back.start.x).toBeGreaterThan(back.end.x);
    const samples = flatten(back.path, 4);
    for (const n of L.nodes) {
      if (n.id === "a" || n.id === "d") continue;
      expect(samples.some((p) => strictlyInside(p, n))).toBe(false);
    }
  });

  test("a skip edge keeps clear of the node it jumps over", () => {
    const spec = normalizeSpec({
      nodes: ["a", "b", "c"].map((id) => ({ id })),
      edges: [{ from: "a", to: "b" }, { from: "b", to: "c" }, { from: "a", to: "c" }],
    }).spec;
    const L = layoutSpec(spec, { direction: "LR" });
    const skip = L.edges.find((e) => e.from === "a" && e.to === "c")!;
    expect(skip.kind).toBe("skip");
    const b = L.nodes.find((n) => n.id === "b")!;
    expect(flatten(skip.path, 4).some((p) => strictlyInside(p, b))).toBe(false);
  });

  test("auto direction: LR for a fan-out, TB for a long chain or a deep wide mesh, and overrides win", () => {
    const fan = normalizeSpec({
      nodes: ["root", "a", "b", "c", "d"].map((id) => ({ id })),
      edges: ["a", "b", "c", "d"].map((to) => ({ from: "root", to })),
    }).spec;
    expect(layoutSpec(fan).dir).toBe("LR");
    expect(layoutSpec(chain(14)).dir).toBe("TB");

    const layers = 10;
    const rows = 6;
    const nodes: { id: string }[] = [];
    const edges: { from: string; to: string }[] = [];
    for (let l = 0; l < layers; l++) {
      for (let r = 0; r < rows; r++) {
        nodes.push({ id: `n${l}_${r}` });
        if (l > 0) {
          edges.push({ from: `n${l - 1}_${r}`, to: `n${l}_${r}` });
          edges.push({ from: `n${l - 1}_${r}`, to: `n${l}_${(r + 1) % rows}` });
        }
      }
    }
    const mesh = normalizeSpec({ nodes, edges }).spec;
    const auto = layoutSpec(mesh);
    const lr = layoutSpec(mesh, { direction: "LR" });
    expect(auto.dir).toBe("TB");
    expect(lr.dir).toBe("LR");
    expect(score(auto)).toBeLessThan(score(lr));

    expect(layoutSpec({ ...chain(3), direction: "TB" }).dir).toBe("TB");
    expect(layoutSpec({ ...chain(14), direction: "LR" }).dir).toBe("LR");
    expect(layoutSpec({ ...chain(3), direction: "TB" }, { direction: "LR" }).dir).toBe("LR");
  });

  test("an edge-less diagram becomes a balanced grid, centered in its frame", () => {
    const spec = normalizeSpec({ nodes: Array.from({ length: 9 }, (_, i) => ({ id: `n${i}`, title: `Item ${i}` })) }).spec;
    const L = layoutSpec(spec);
    const ratio = L.contentW / L.contentH;
    expect(ratio).toBeGreaterThan(1);
    expect(ratio).toBeLessThan(3);
    expect(Math.abs(L.ox * 2 + L.contentW - L.width)).toBeLessThan(1);
    expect(new Set(L.nodes.map((n) => Math.round(n.y))).size).toBeGreaterThan(1);
    for (let i = 0; i < L.nodes.length; i++) {
      for (let j = i + 1; j < L.nodes.length; j++) expect(overlaps(L.nodes[i]!, L.nodes[j]!)).toBe(false);
    }
  });

  test("content is centered in the canvas and the header makes room for the title", () => {
    const spec = normalizeSpec({ title: "Title", subtitle: "Sub", nodes: [{ id: "a" }, { id: "b" }], edges: [{ from: "a", to: "b" }] }).spec;
    const L = layoutSpec(spec);
    expect(Math.abs(L.ox * 2 + L.contentW - L.width)).toBeLessThan(1);
    expect(L.title).not.toBeNull();
    expect(L.oy).toBeGreaterThan(L.subtitle!.y);
    const bare = layoutSpec(spec, { header: false });
    expect(bare.title).toBeNull();
    expect(bare.oy).toBeLessThanOrEqual(L.oy);
  });

  test("an edge label widens the gap it sits in", () => {
    const plain = normalizeSpec({ nodes: [{ id: "a" }, { id: "b" }], edges: [{ from: "a", to: "b" }] }).spec;
    const labeled = normalizeSpec({ nodes: [{ id: "a" }, { id: "b" }], edges: [{ from: "a", to: "b", label: "a fairly long edge label" }] }).spec;
    expect(layoutSpec(labeled, { direction: "LR" }).contentW).toBeGreaterThan(layoutSpec(plain, { direction: "LR" }).contentW);
  });

  test("compact drops the desktop minimum frame, so a phone-width chain keeps its labels near full size", () => {
    const spec = normalizeSpec({ nodes: [{ id: "a" }, { id: "b" }, { id: "c" }], edges: [["a", "b"], ["b", "c"], { from: "c", to: "a", style: "dashed", label: "trust-labeled replies loop back" }] }).spec;
    const desk = layoutSpec(spec, { direction: "TB" });
    const phone = layoutSpec(spec, { direction: "TB", compact: true });
    expect(desk.width).toBeGreaterThanOrEqual(720);
    expect(phone.width).toBeLessThan(desk.width);
    expect(phone.width).toBeLessThan(500);
    // Still a frame around everything: every node, and the feedback arc, inside the canvas.
    for (const n of phone.nodes) {
      expect(phone.ox + n.x).toBeGreaterThan(0);
      expect(phone.ox + n.x + n.w).toBeLessThan(phone.width);
      expect(phone.oy + n.y + n.h).toBeLessThan(phone.height);
    }
    for (const e of phone.edges) {
      for (const c of e.path) for (const pt of [c.a, c.b, c.c, c.d]) {
        expect(phone.ox + pt.x).toBeGreaterThanOrEqual(0);
        expect(phone.ox + pt.x).toBeLessThanOrEqual(phone.width);
      }
      // The feedback arc's label pill sits on its bow, outside the node box: still inside the frame.
      if (e.label) {
        expect(phone.ox + e.mid.x - e.label.w / 2).toBeGreaterThanOrEqual(0);
        expect(phone.ox + e.mid.x + e.label.w / 2).toBeLessThanOrEqual(phone.width);
      }
    }
  });

  test("empty and single-node specs lay out without throwing", () => {
    expect(layoutSpec(normalizeSpec({}).spec).nodes).toEqual([]);
    const one = layoutSpec(normalizeSpec({ nodes: [{ id: "solo" }] }).spec);
    expect(one.nodes).toHaveLength(1);
    expect(one.width).toBeGreaterThan(one.nodes[0]!.w);
  });
});

describe("wrapText", () => {
  test("wraps on words, cuts with an ellipsis, splits unbreakable words", () => {
    expect(wrapText("short", 200, 17, "clean", 2)).toEqual(["short"]);
    const lines = wrapText("alpha beta gamma delta epsilon zeta eta theta", 120, 17, "clean", 2);
    expect(lines).toHaveLength(2);
    expect(lines[1]!.endsWith("\u2026")).toBe(true);
    expect(wrapText("x".repeat(80), 100, 17, "clean", 3).length).toBeGreaterThan(1);
    expect(wrapText("", 100, 17, "clean", 2)).toEqual([]);
  });
});
