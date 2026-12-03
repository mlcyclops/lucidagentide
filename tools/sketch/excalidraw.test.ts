// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { toExcalidraw, type ExcalidrawElement } from "./excalidraw.ts";
import { normalizeSpec } from "./spec.ts";

const spec = () => normalizeSpec({
  title: "Scene",
  subtitle: "for Excalidraw",
  nodes: [
    { id: "a", title: "Start", shape: "ellipse", step: 1 },
    { id: "b", title: "Decide", subtitle: "yes or no", shape: "diamond" },
    { id: "c", title: "Work", shape: "rect", fill: "hachure" },
    { id: "d", title: "Store", shape: "database" },
  ],
  edges: [
    { from: "a", to: "b", label: "go" },
    { from: "b", to: "c", style: "dashed" },
    { from: "c", to: "d", route: "elbow" },
    { from: "d", to: "a", arrow: "both" },
  ],
  zones: [{ id: "z", label: "Backend", nodes: ["c", "d"] }],
}).spec;

const byId = (els: ExcalidrawElement[], id: string): ExcalidrawElement => els.find((e) => e.id === id)!;
const num = (el: ExcalidrawElement, key: string): number => el[key] as number;

describe("toExcalidraw", () => {
  test("a valid, deterministic scene that survives a JSON round trip", () => {
    const scene = toExcalidraw(spec());
    expect(scene.type).toBe("excalidraw");
    expect(scene.version).toBe(2);
    expect(scene.source).not.toMatch(/https?:/);
    expect(JSON.stringify(scene)).toBe(JSON.stringify(toExcalidraw(spec())));
    expect(JSON.parse(JSON.stringify(scene))).toEqual(scene);
    const ids = scene.elements.map((e) => e.id as string);
    expect(new Set(ids).size).toBe(ids.length);
    for (const el of scene.elements) {
      for (const key of ["id", "type", "x", "y", "width", "height", "strokeColor", "backgroundColor", "fillStyle", "seed", "version", "isDeleted"]) {
        expect(key in el).toBe(true);
      }
    }
  });

  test("one shape per node and one arrow per edge", () => {
    const s = spec();
    const els = toExcalidraw(s).elements;
    const shapes = els.filter((e) => (e.id as string).startsWith("n-"));
    expect(shapes).toHaveLength(s.nodes.length);
    expect(shapes.map((e) => e.type).sort()).toEqual(["diamond", "ellipse", "rectangle", "rectangle"]);
    const arrows = els.filter((e) => e.type === "arrow");
    expect(arrows).toHaveLength(s.edges.length);
    expect(byId(els, "n-c").fillStyle).toBe("hachure");
    expect(els.find((e) => e.id === "z-z")?.strokeStyle).toBe("dashed");
  });

  test("arrow endpoints are bound to the shapes and sit on their outlines", () => {
    const s = spec();
    const els = toExcalidraw(s).elements;
    const onOutline = (px: number, py: number, shape: ExcalidrawElement): boolean => {
      const x = num(shape, "x");
      const y = num(shape, "y");
      const w = num(shape, "width");
      const h = num(shape, "height");
      const within = px >= x - 1 && px <= x + w + 1 && py >= y - 1 && py <= y + h + 1;
      return within && (Math.abs(px - x) < 1 || Math.abs(px - x - w) < 1 || Math.abs(py - y) < 1 || Math.abs(py - y - h) < 1);
    };
    for (const edge of s.edges) {
      const arrow = byId(els, `e-${edge.id}`);
      const start = arrow.startBinding as { elementId: string };
      const end = arrow.endBinding as { elementId: string };
      expect(start.elementId).toBe(`n-${edge.from}`);
      expect(end.elementId).toBe(`n-${edge.to}`);
      const pts = arrow.points as number[][];
      expect(pts[0]).toEqual([0, 0]);
      expect(pts.length).toBeGreaterThanOrEqual(2);
      const last = pts[pts.length - 1]!;
      expect(onOutline(num(arrow, "x"), num(arrow, "y"), byId(els, start.elementId))).toBe(true);
      expect(onOutline(num(arrow, "x") + last[0]!, num(arrow, "y") + last[1]!, byId(els, end.elementId))).toBe(true);
      for (const nodeId of [edge.from, edge.to]) {
        const bound = byId(els, `n-${nodeId}`).boundElements as { id: string; type: string }[];
        expect(bound.some((b) => b.id === arrow.id && b.type === "arrow")).toBe(true);
      }
    }
  });

  test("labels are bound text, styles carry over, and nothing floats unbound", () => {
    const s = spec();
    const els = toExcalidraw(s).elements;
    const ids = new Set(els.map((e) => e.id));
    for (const el of els.filter((e) => e.type === "text")) {
      const container = el.containerId as string | null;
      if (container !== null) expect(ids.has(container)).toBe(true);
    }
    const label = byId(els, "et-e1");
    expect(label.text).toBe("go");
    expect(label.containerId).toBe("e-e1");
    expect(byId(els, "e-e1").boundElements).toEqual([{ id: "et-e1", type: "text" }]);
    expect(byId(els, "nt-a").text).toBe("1. Start");
    expect(byId(els, "nt-b").text).toBe("Decide\nyes or no");
    expect(byId(els, "e-e2").strokeStyle).toBe("dashed");
    expect(byId(els, "e-e4").startArrowhead).toBe("arrow");
    expect(byId(els, "e-e1").startArrowhead).toBeNull();
    expect(els.some((e) => e.id === "title" && e.text === "Scene")).toBe(true);
  });

  test("dark theme changes the canvas, not the structure", () => {
    const light = toExcalidraw(spec());
    const dark = toExcalidraw(spec(), { theme: "dark" });
    expect(light.appState.viewBackgroundColor).toBe("#ffffff");
    expect(dark.appState.viewBackgroundColor).toBe("#1e1e1e");
    expect(dark.elements).toHaveLength(light.elements.length);
  });
});
