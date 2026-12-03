// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { LIMITS, PALETTE, normalizeDoc, normalizeSpec, resolveColor } from "./spec.ts";

const hex = (name: string): string => PALETTE.find((p) => p.name === name)!.hex;

describe("normalizeSpec aliases", () => {
  test("label, shape, color and edge endpoint aliases", () => {
    const { spec, warnings } = normalizeSpec({
      nodes: [
        { id: "a", text: "Web app", shape: "circle", color: "green", description: "React SPA" },
        { id: "b", label: "Postgres", shape: "database" },
        { id: "c", title: "Gate", shape: "decision", color: "red" },
        { id: "d", title: "Memo", shape: "note" },
        { id: "e", title: "Box", shape: "box", color: "orange" },
        { id: "f", title: "Who", shape: "actor", color: "gray" },
        { id: "g", title: "Hub", shape: "db", color: "#0070F3" },
      ],
      edges: [
        { source: "a", target: "b", style: "async", route: "elbow", label: "reads" },
        { from: "b", to: "c", style: "curved" },
        ["c", "d", "note"],
      ],
    });
    expect(warnings).toEqual([]);
    expect(spec.nodes.map((n) => n.shape)).toEqual(["ellipse", "cylinder", "diamond", "note", "rect", "ellipse", "cylinder"]);
    expect(spec.nodes[0]!.title).toBe("Web app");
    expect(spec.nodes[0]!.subtitle).toBe("React SPA");
    expect(spec.nodes[0]!.color).toBe(hex("emerald"));
    expect(spec.nodes[2]!.color).toBe(hex("rose"));
    expect(spec.nodes[4]!.color).toBe(hex("amber"));
    expect(spec.nodes[5]!.color).toBe(hex("carbon"));
    expect(spec.nodes[6]!.color).toBe("#0070f3");
    expect(spec.edges).toHaveLength(3);
    expect(spec.edges[0]).toMatchObject({ from: "a", to: "b", dash: "dashed", route: "elbow", label: "reads" });
    expect(spec.edges[1]).toMatchObject({ dash: "solid", route: "curved" });
    expect(spec.edges[2]).toMatchObject({ from: "c", to: "d", label: "note" });
  });

  test("a two-line label in one string splits into title and subtitle", () => {
    const { spec } = normalizeSpec({ nodes: [{ id: "a", label: "API gateway\nrate limits and auth" }] });
    expect(spec.nodes[0]).toMatchObject({ title: "API gateway", subtitle: "rate limits and auth" });
  });

  test("role words and CSS names map onto the semantic palette", () => {
    expect(resolveColor("client")).toBe(hex("blue"));
    expect(resolveColor("LLM")).toBe(hex("purple"));
    expect(resolveColor("cache")).toBe(hex("cyan"));
    expect(resolveColor("queue")).toBe(hex("amber"));
    expect(resolveColor("yellow")).toBe(hex("amber"));
    expect(resolveColor("black")).toBe(hex("carbon"));
    expect(resolveColor("#abc")).toBe("#aabbcc");
    expect(resolveColor("not-a-color")).toBeNull();
  });

  test("prototype member names are not mistaken for known words", () => {
    const { spec, warnings } = normalizeSpec({
      nodes: [{ id: "a", title: "A", shape: "constructor", color: "__proto__" }, { id: "b", title: "B" }],
      edges: [{ from: "a", to: "b", style: "toString", route: "hasOwnProperty" }],
    });
    expect(spec.nodes[0]!.shape).toBe("rect");
    expect(spec.edges[0]).toMatchObject({ dash: "solid", route: "curved" });
    expect(warnings.length).toBeGreaterThan(0);
  });

  test("default colors follow the shape", () => {
    const { spec } = normalizeSpec({ nodes: [{ id: "a", shape: "ellipse" }, { id: "b", shape: "cylinder" }, { id: "c" }] });
    expect(spec.nodes.map((n) => n.color)).toEqual([hex("blue"), hex("cyan"), hex("emerald")]);
  });
});

describe("normalizeSpec safety and limits", () => {
  test("ids are sanitized and unique, and edges may still use the raw id", () => {
    const { spec, warnings } = normalizeSpec({
      nodes: [{ id: "my node/1<script>", title: "x" }, { id: "my node/1<script>", title: "y" }, { title: "No id here" }],
      edges: [{ from: "my node/1<script>", to: "No id here" }],
    });
    for (const n of spec.nodes) expect(n.id).toMatch(/^[A-Za-z0-9_-]+$/);
    expect(new Set(spec.nodes.map((n) => n.id)).size).toBe(3);
    expect(spec.edges).toHaveLength(1);
    expect(warnings.some((w) => w.includes("duplicate node id"))).toBe(true);
  });

  test("labels are clipped to 80 characters with an ellipsis", () => {
    const long = "x".repeat(200);
    const { spec, warnings } = normalizeSpec({
      nodes: [{ id: "a", title: long, subtitle: long }, { id: "b", title: "b" }],
      edges: [{ from: "a", to: "b", label: long }],
    });
    expect(Array.from(spec.nodes[0]!.title)).toHaveLength(LIMITS.label);
    expect(spec.nodes[0]!.title.endsWith("\u2026")).toBe(true);
    expect(Array.from(spec.nodes[0]!.subtitle)).toHaveLength(LIMITS.label);
    expect(Array.from(spec.edges[0]!.label).length).toBeLessThanOrEqual(LIMITS.edgeLabel);
    expect(warnings.some((w) => w.includes("clipped to 80"))).toBe(true);
  });

  test("at most 200 nodes and 400 edges survive", () => {
    const nodes = Array.from({ length: 250 }, (_, i) => ({ id: `n${i}`, title: `Node ${i}` }));
    const edges = Array.from({ length: 600 }, (_, i) => ({ from: `n${i % 200}`, to: `n${(i * 7 + 1) % 200}` }));
    const { spec, warnings } = normalizeSpec({ nodes, edges });
    expect(spec.nodes).toHaveLength(LIMITS.nodes);
    expect(spec.edges.length).toBeLessThanOrEqual(LIMITS.edges);
    expect(warnings.some((w) => w.includes("only the first 200 of 250 nodes"))).toBe(true);
    expect(warnings.some((w) => w.includes("only the first 400 of 600 edges"))).toBe(true);
  });

  test("control and bidi characters are stripped from text", () => {
    const { spec } = normalizeSpec({ nodes: [{ id: "a", title: "ok\u0000\u0007\u202Ehidden" }] });
    expect(spec.nodes[0]!.title).toBe("okhidden");
  });

  test("bad edges are dropped with a warning, never thrown", () => {
    const { spec, warnings } = normalizeSpec({
      nodes: [{ id: "a" }, { id: "b" }],
      edges: [{ from: "a", to: "ghost" }, { from: "a", to: "a" }, { from: "a", to: "b" }, { from: "a", to: "b" }, 5, null],
    });
    expect(spec.edges).toHaveLength(1);
    expect(warnings.length).toBeGreaterThanOrEqual(4);
  });

  test("garbage input yields an empty spec", () => {
    for (const raw of [null, undefined, 3, "text", [], { nodes: "no" }]) {
      const { spec, warnings } = normalizeSpec(raw);
      expect(spec.nodes).toEqual([]);
      expect(warnings.length).toBeGreaterThan(0);
    }
  });

  test("hachure is kept for at most two hero nodes", () => {
    const { spec, warnings } = normalizeSpec({
      nodes: [1, 2, 3, 4].map((i) => ({ id: `n${i}`, fill: "hachure" })),
    });
    expect(spec.nodes.filter((n) => n.fill !== "soft")).toHaveLength(2);
    expect(warnings.some((w) => w.includes("hero"))).toBe(true);
  });
});

describe("zones, steps and legend", () => {
  test("zones collect members from the zone and from node.zone, first zone wins", () => {
    const { spec, warnings } = normalizeSpec({
      nodes: [{ id: "a", zone: "Edge" }, { id: "b" }, { id: "c" }, { id: "d" }],
      zones: [{ id: "core", label: "Core", nodes: ["b", "c"] }, { id: "other", nodes: ["c", "ghost"] }, { label: "Empty" }],
    });
    const core = spec.zones.find((z) => z.id === "core")!;
    expect(core.nodes).toEqual(["b", "c"]);
    expect(spec.zones.find((z) => z.label === "Edge")!.nodes).toEqual(["a"]);
    expect(spec.zones.find((z) => z.id === "other")).toBeUndefined();
    expect(spec.zones.every((z) => z.nodes.length > 0 && /^#[0-9a-f]{6}$/.test(z.color))).toBe(true);
    expect(warnings.some((w) => w.includes("is in zones"))).toBe(true);
  });

  test("step numbers are clamped to whole numbers 1 to 99", () => {
    const { spec } = normalizeSpec({ nodes: [{ id: "a", step: 3.4 }, { id: "b", step: 0 }, { id: "c", step: "7" }, { id: "d", step: 500 }] });
    expect(spec.nodes.map((n) => n.step)).toEqual([3, null, 7, 99]);
  });

  test("legend: true lists the roles in use, an array is taken as given", () => {
    const auto = normalizeSpec({ legend: true, nodes: [{ id: "a", color: "blue" }, { id: "b", color: "queue" }] }).spec;
    expect(auto.legend.map((l) => l.label)).toEqual(["Client / API", "Queue / eval"]);
    const custom = normalizeSpec({ legend: [{ color: "rose", label: "Danger" }, { color: "nope", label: "skipped" }] }).spec;
    expect(custom.legend).toEqual([{ color: hex("rose"), label: "Danger" }]);
  });

  test("direction aliases", () => {
    expect(normalizeSpec({ direction: "left-to-right" }).spec.direction).toBe("LR");
    expect(normalizeSpec({ layout: "TD" }).spec.direction).toBe("TB");
    expect(normalizeSpec({ direction: "sideways" }).spec.direction).toBe("auto");
  });
});

describe("normalizeDoc", () => {
  test("a single spec becomes a one-diagram document", () => {
    const { doc } = normalizeDoc({ title: "Solo", nodes: [{ id: "a" }] });
    expect(doc.title).toBe("Solo");
    expect(doc.diagrams).toHaveLength(1);
    expect(doc.diagrams[0]!.heading).toBe("");
  });

  test("a multi-diagram document keeps ids unique and warnings prefixed", () => {
    const { doc, warnings } = normalizeDoc({
      title: "Repo",
      subtitle: "How it works",
      diagrams: [
        { id: "ctx", heading: "Context", description: "Who talks to what.", spec: { nodes: [{ id: "a" }, { id: "b" }], edges: [{ from: "a", to: "zzz" }] } },
        { id: "ctx", heading: "Containers", spec: { nodes: [{ id: "a" }] } },
        { heading: "No id", nodes: [{ id: "x" }] },
      ],
    });
    expect(doc.diagrams.map((d) => d.id)).toEqual(["ctx", "ctx_2", "No_id"]);
    expect(doc.diagrams[0]!.description).toBe("Who talks to what.");
    expect(doc.diagrams[0]!.spec.title).toBe("Context");
    expect(doc.diagrams[2]!.spec.nodes[0]!.id).toBe("x");
    expect(warnings.some((w) => w.startsWith("ctx: edge"))).toBe(true);
  });
});
