// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG11 (ADR-0716): the climbing model: a tree as a climbing graph (banyans and palms), climbing up the trunk to
// the top and out to a leaf with the held arrows, picking a branch at a fork, climbing down to the ground, turning
// back mid-segment, positions on the segments, and the deterministic tackle caches (one per tree, a rod every third).

import { describe, expect, test } from "bun:test";
import {
  CLIMB_LIMB_SPEED, CLIMB_TRUNK_SPEED, climbChoices, climbGraph, climbHeight, climbPos, climbStep, startClimb, tackleCaches,
  type ClimbEvent, type ClimbGraph, type ClimbInput, type ClimbState,
} from "./kgw_climb.ts";
import { demoGraph, growForest, palmForest, type KgwForest, type KgwLeaf, type Vec3 } from "./kgw_model.ts";
import { NAME_MAX } from "./kgw_tackle.ts";

const NONE: ClimbInput = { up: false, down: false, left: false, right: false };
const UP: ClimbInput = { ...NONE, up: true };
const DOWN: ClimbInput = { ...NONE, down: true };
const DT = 0.1;

const leaf = (id: string, tree: number, depth: number, parent: string | null, pos: Vec3, trust = "trusted"): KgwLeaf =>
  ({ id, name: id, kind: "user:topic", trust, degree: 1, tree, depth, parent, pos, weight: 0.5 });

/** Two trees: tree 0 at (0, 0, 10) with a 5 m trunk, its root r 1 m above the top, a fork to a (left, seen from the
 *  cabin) and b (right), a deep leaf a1 3 m past a; tree 1 with its root z alone. */
function handForest(): KgwForest {
  const leaves: KgwLeaf[] = [
    leaf("r", 0, 0, null, [0, 6, 10]),
    leaf("a", 0, 1, "r", [2, 6, 10]),
    leaf("b", 0, 1, "r", [-2, 6, 10]),
    leaf("a1", 0, 2, "a", [2, 6, 13]),
    leaf("z", 1, 0, null, [10, 5, 0]),
  ];
  return {
    trees: [
      { index: 0, root: "r", base: [0, 0, 10], top: [0, 5, 10], crown: 3, size: 4 },
      { index: 1, root: "z", base: [10, 0, 0], top: [10, 4, 0], crown: 2, size: 1 },
    ],
    leaves: new Map(leaves.map((l) => [l.id, l])),
    limbs: [], veins: [], roots: [], maxDegree: 1,
  };
}

/** Step with `i` until something happens. */
function until(g: ClimbGraph, s: ClimbState, i: ClimbInput, max = 5000): { state: ClimbState; ev: ClimbEvent[]; at: string | null; steps: number } {
  let state = s;
  for (let steps = 1; steps <= max; steps++) {
    const r = climbStep(g, state, i, DT);
    state = r.state;
    if (r.ev.length) return { ...r, steps };
  }
  throw new Error("nothing happened");
}

/** Climb from the base to the fork at r (the climber waits there, ↑ still held). */
function toFork(g: ClimbGraph): ClimbState {
  const top = until(g, startClimb(g), UP);
  const fork = until(g, top.state, UP);
  expect(fork.at).toBe("r");
  return fork.state;
}

const close = (a: Vec3, b: Vec3): void => { for (let k = 0; k < 3; k++) expect(a[k]!).toBeCloseTo(b[k]!, 6); };

describe("climbGraph", () => {
  test("the hand forest: base, trunk top, leaves under their parents, children left to right", () => {
    const g = climbGraph(handForest(), 0);
    expect(g.root).toBe("base:0");
    expect(g.tree).toBe(0);
    expect([...g.nodes.keys()].sort()).toEqual(["a", "a1", "b", "base:0", "r", "top:0"]);
    expect(g.nodes.get("base:0")).toMatchObject({ parent: null, children: ["top:0"], leaf: null });
    expect(g.nodes.get("top:0")).toMatchObject({ parent: "base:0", children: ["r"], leaf: null });
    expect(g.nodes.get("r")).toMatchObject({ parent: "top:0", children: ["a", "b"], leaf: "r" });
    expect(g.nodes.get("a1")).toMatchObject({ parent: "a", children: [], leaf: "a1" });
    close(g.nodes.get("base:0")!.pos, [0, 0, 10]);
    close(g.nodes.get("top:0")!.pos, [0, 5, 10]);
    expect(climbGraph(handForest(), 1).nodes.size).toBe(3);
  });

  test("an unknown tree has only its base and nothing to climb", () => {
    const g = climbGraph(handForest(), 7);
    expect(g.nodes.size).toBe(1);
    expect(climbChoices(g, startClimb(g))).toEqual([]);
    expect(climbStep(g, startClimb(g), UP, DT).state.t).toBe(0);
  });

  const banyan = growForest(demoGraph());
  const palms = palmForest(banyan);
  for (const [label, f] of [["banyan", banyan], ["palm", palms]] as const) {
    test(`every ${label} tree of the demo graph: base to top to its crown root, every leaf under its parent`, () => {
      expect(f.trees.length).toBeGreaterThan(1);
      for (const t of f.trees) {
        const g = climbGraph(f, t.index);
        const mine = [...f.leaves.values()].filter((l) => l.tree === t.index);
        const top = `top:${t.index}`;
        expect(g.nodes.size).toBe(mine.length + 2);
        expect(g.nodes.get(g.root)!.children).toEqual([top]);
        close(g.nodes.get(g.root)!.pos, t.base);
        close(g.nodes.get(top)!.pos, t.top);
        expect(g.nodes.get(top)!.children).toEqual([t.root]);
        for (const l of mine) {
          const n = g.nodes.get(l.id)!;
          expect(n.leaf).toBe(l.id);
          expect(n.parent).toBe(l.parent ?? top);
          close(n.pos, l.pos);
          expect(g.nodes.get(n.parent!)!.children).toContain(l.id);
          expect(new Set(n.children).size).toBe(n.children.length);
        }
      }
    });
  }

  test("a palm's crown root sits at its palm's heart", () => {
    for (const t of palms.trees) {
      const palm = palms.palms!.find((p) => p.head === t.root)!;
      close(climbGraph(palms, t.index).nodes.get(t.root)!.pos, palm.heart);
    }
  });
});

describe("climbStep", () => {
  test("↑ held climbs the trunk at 1.2 m/s and says top, then the fork above it", () => {
    const g = climbGraph(handForest(), 0);
    const s0 = startClimb(g);
    expect(s0).toMatchObject({ from: "base:0", to: "top:0", t: 0, choice: 0 });
    expect(climbChoices(g, s0)).toEqual(["top:0"]);
    const top = until(g, s0, UP);
    expect(top.ev).toEqual(["arrive", "top"]);
    expect(top.at).toBe("top:0");
    expect(top.steps).toBe(Math.ceil(5 / CLIMB_TRUNK_SPEED / DT));
    expect(top.state.moving).toBe(true);
    const fork = until(g, top.state, UP);
    expect(fork.ev).toEqual(["arrive", "fork", "leaf"]);
    expect(fork.steps).toBe(Math.ceil(1 / CLIMB_LIMB_SPEED / DT));
    expect(fork.state).toMatchObject({ from: "r", to: "a", t: 0, choice: 0, wait: true });
    expect(climbChoices(g, fork.state)).toEqual(["a", "b"]);
    expect(climbHeight(g, fork.state)).toBeCloseTo(6, 6);
  });

  test("a held ↑ waits at a fork until it is let go, then climbs the chosen branch to a deep leaf", () => {
    const g = climbGraph(handForest(), 0);
    const fork = toFork(g);
    const held = climbStep(g, fork, UP, DT);
    expect(held.state).toMatchObject({ from: "r", t: 0 });
    expect(held.at).toBe("r");
    const released = climbStep(g, held.state, NONE, DT).state;
    expect(released.wait).toBe(false);
    const a = until(g, released, UP);
    expect(a.ev).toEqual(["arrive", "leaf"]);
    expect(a.at).toBe("a");
    expect(a.steps).toBe(Math.ceil(2 / CLIMB_LIMB_SPEED / DT));
    const a1 = until(g, a.state, UP);
    expect(a1.ev).toEqual(["arrive", "leaf"]);
    expect(a1.at).toBe("a1");
    expect(climbChoices(g, a1.state)).toEqual([]);
    expect(a1.state.to).toBe("a1");
    expect(climbStep(g, a1.state, UP, DT).state).toMatchObject({ from: "a1", t: 0 });
    close(climbPos(g, a1.state), [2, 6, 13]);
  });

  test("← and → cycle the fork's choice (wrapping); a turn with ↑ held climbs on at once", () => {
    const g = climbGraph(handForest(), 0);
    const fork = climbStep(g, toFork(g), NONE, DT).state;
    const r1 = climbStep(g, fork, { ...NONE, right: true }, DT).state;
    expect(r1).toMatchObject({ choice: 1, to: "b", from: "r", t: 0 });
    const r2 = climbStep(g, r1, { ...NONE, right: true }, DT).state;
    expect(r2).toMatchObject({ choice: 0, to: "a" });
    const l1 = climbStep(g, r2, { ...NONE, left: true }, DT).state;
    expect(l1).toMatchObject({ choice: 1, to: "b" });
    expect(climbStep(g, l1, { ...NONE, left: true, right: true }, DT).state.choice).toBe(1);
    const b = until(g, l1, UP);
    expect(b.ev).toEqual(["arrive", "leaf"]);
    expect(b.at).toBe("b");

    const turning = climbStep(g, toFork(g), { ...UP, right: true }, DT).state;
    expect(turning).toMatchObject({ from: "r", to: "b", choice: 1, moving: true });
    expect(turning.t).toBeGreaterThan(0);
  });

  test("↓ held climbs back down through every node to the ground; at the fork ↑ would go back the same way", () => {
    const g = climbGraph(handForest(), 0);
    const fork = climbStep(g, toFork(g), { ...NONE, right: true }, DT).state;
    const b = until(g, fork, UP).state;
    const r = until(g, b, DOWN);
    expect(r.ev).toEqual(["arrive", "fork", "leaf"]);
    expect(r.state).toMatchObject({ from: "r", to: "b", choice: 1, t: 0 });
    const top = until(g, r.state, DOWN);
    expect(top.ev).toEqual(["arrive", "top"]);
    const ground = until(g, top.state, DOWN);
    expect(ground.ev).toEqual(["arrive", "ground"]);
    expect(ground.at).toBe("base:0");
    expect(ground.state).toMatchObject({ from: "base:0", to: "top:0", t: 0, moving: false });
    expect(climbStep(g, ground.state, DOWN, DT).ev).toEqual(["ground"]);
    expect(climbStep(g, startClimb(g), DOWN, DT).ev).toEqual(["ground"]);
  });

  test("turning back mid-segment, and no keys holds the place", () => {
    const g = climbGraph(handForest(), 0);
    let s = startClimb(g);
    for (let k = 0; k < 10; k++) s = climbStep(g, s, UP, DT).state;
    expect(s).toMatchObject({ from: "base:0", to: "top:0", moving: true });
    expect(s.t).toBeCloseTo((CLIMB_TRUNK_SPEED * 1) / 5, 6);
    for (let k = 0; k < 5; k++) s = climbStep(g, s, DOWN, DT).state;
    expect(s.t).toBeCloseTo((CLIMB_TRUNK_SPEED * 0.5) / 5, 6);
    expect(climbHeight(g, s)).toBeCloseTo(0.6, 6);
    expect(climbChoices(g, s)).toEqual([]);
    const still = climbStep(g, s, NONE, DT);
    expect(still.state.t).toBeCloseTo(s.t, 9);
    expect(still.state.moving).toBe(false);
    expect(still.at).toBeNull();
    expect(climbStep(g, s, { ...NONE, up: true, down: true }, DT).state.t).toBeCloseTo(s.t, 9);
    const ground = until(g, s, DOWN);
    expect(ground.ev).toEqual(["arrive", "ground"]);
    expect(ground.steps).toBeGreaterThanOrEqual(5);
    expect(ground.steps).toBeLessThanOrEqual(6);
  });

  test("positions interpolate along a limb; the speed scales both climbing speeds", () => {
    const g = climbGraph(handForest(), 0);
    let s = climbStep(g, toFork(g), NONE, DT).state;
    for (let k = 0; k < 5; k++) s = climbStep(g, s, UP, DT).state;
    expect(s).toMatchObject({ from: "r", to: "a" });
    expect(s.t).toBeCloseTo((CLIMB_LIMB_SPEED * 0.5) / 2, 6);
    close(climbPos(g, s), [CLIMB_LIMB_SPEED * 0.5, 6, 10]);
    let fast = startClimb(g);
    let steps = 0;
    while (!climbStep(g, fast, UP, DT, 2).ev.length) { fast = climbStep(g, fast, UP, DT, 2).state; steps++; }
    expect(steps + 1).toBe(Math.ceil(5 / (CLIMB_TRUNK_SPEED * 2) / DT));
  });

  test("a state from another graph restarts at the base", () => {
    const g = climbGraph(handForest(), 0);
    const r = climbStep(g, { tree: 0, from: "nowhere", to: "r", t: 0.5, choice: 0, moving: true }, UP, DT);
    expect(r.state).toMatchObject({ from: "base:0", t: 0 });
    expect(r.ev).toEqual([]);
  });

  test("an autopilot climbs every palm and banyan tree of the demo graph out to a leaf at the end of a branch", () => {
    for (const f of [growForest(demoGraph()), palmForest(growForest(demoGraph()))]) {
      for (const t of f.trees) {
        const g = climbGraph(f, t.index);
        let s = startClimb(g);
        let reached: string | null = null, tops = 0;
        for (let k = 0; k < 20000 && !reached; k++) {
          const r = climbStep(g, s, s.wait ? NONE : UP, DT);
          s = r.state;
          if (r.ev.includes("top")) tops++;
          if (r.ev.includes("leaf") && !climbChoices(g, s).length) reached = r.at;
        }
        expect(tops).toBe(1);
        expect(reached).not.toBeNull();
        expect(f.leaves.get(reached!)!.tree).toBe(t.index);
      }
    }
  });
});

describe("tackleCaches", () => {
  const f = growForest(demoGraph());
  const caches = tackleCaches(f);

  test("deterministic, one per tree on one of its leaves, a rod on every third tree", () => {
    expect(JSON.stringify([...tackleCaches(growForest(demoGraph()))])).toBe(JSON.stringify([...caches]));
    expect(caches.size).toBe(f.trees.length);
    expect(new Set([...caches.values()].map((c) => c.tree))).toEqual(new Set(f.trees.map((t) => t.index)));
    for (const [key, c] of caches) {
      const l = f.leaves.get(c.leaf)!;
      expect(key).toBe(c.leaf);
      expect(l.tree).toBe(c.tree);
      const deep = [...f.leaves.values()].some((x) => x.tree === c.tree && x.depth >= 2 && x.trust === "trusted");
      if (deep) { expect(l.depth).toBeGreaterThanOrEqual(2); expect(l.trust).toBe("trusted"); }
      expect(c.kind).toBe(c.tree % 3 === 0 ? "rod" : "lure");
      expect(c.design.name.length).toBeLessThanOrEqual(NAME_MAX);
      if (c.kind === "rod") {
        expect(c.count).toBe(1);
        expect(c.design.id).toMatch(/^rod:cache-[0-9a-f]{8}$/);
        expect(c.design.name).toMatch(/^[A-Z][a-z]+ (Cane|Glass|Graphite|Carbon|Driftwood) Rod$/);
        expect(c.design.build.color).not.toBe(c.design.build.wrap);
        expect(c.design.build.lengthM).toBeGreaterThanOrEqual(1.8);
        expect(c.design.build.lengthM).toBeLessThanOrEqual(3.6);
      } else {
        expect(c.count).toBeGreaterThanOrEqual(3);
        expect(c.count).toBeLessThanOrEqual(5);
        expect(c.design.id).toMatch(/^lure:cache-[0-9a-f]{8}$/);
        expect(c.design.name).toMatch(/^[A-Z][a-z]+ [A-Z][a-z]+ (Spinner|Crankbait|Spoon|Jig|Popper|Worm|Fly)$/);
        expect(c.design.build.kind).not.toBe("leviathan");
        expect(c.design.build.body).not.toBe(c.design.build.accent);
        expect(c.design.quality).toBeGreaterThanOrEqual(0.6);
        expect(c.design.quality).toBeLessThanOrEqual(0.95);
      }
    }
    expect([...caches.values()].some((c) => c.kind === "rod")).toBe(true);
  });

  test("the palm grove hides the same caches; the hand forest's rod sits on its only deep leaf", () => {
    expect(JSON.stringify([...tackleCaches(palmForest(f))])).toBe(JSON.stringify([...caches]));
    const hand = tackleCaches(handForest());
    expect([...hand.keys()].sort()).toEqual(["a1", "z"]);
    expect(hand.get("a1")).toMatchObject({ tree: 0, kind: "rod", count: 1 });
    expect(hand.get("z")).toMatchObject({ tree: 1, kind: "lure" });
  });
});
