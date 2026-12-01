// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG1 (ADR-0705): the Knowledge World's pure model: the forest a graph grows, the treasures it hides, the
// saved collection and the cabin walk.

import { describe, expect, test } from "bun:test";
import {
  avatarRoster, canPlace, collect, DEFAULT_SAVE, demoGraph, eggId, eggsFor, grant, growForest, hang, inChest, LAKE_ARC, OWNED_MAX, parseSave, place,
  resolveBody, type KgwPoolItem,
} from "./kgw_model.ts";

const POOL: KgwPoolItem[] = Array.from({ length: 40 }, (_, i) => ({ id: `p:item-${i}`, rarity: (["common", "uncommon", "rare", "legendary"] as const)[i % 4]! }));

describe("growForest", () => {
  const g = demoGraph(140);
  const f = growForest(g);

  test("every node is one leaf of one tree, hanging from a leaf of the same tree", () => {
    expect(f.leaves.size).toBe(g.nodes.length);
    for (const l of f.leaves.values()) {
      if (l.parent === null) { expect(f.trees[l.tree]!.root).toBe(l.id); continue; }
      expect(f.leaves.get(l.parent)!.tree).toBe(l.tree);
      expect(f.leaves.get(l.parent)!.depth).toBe(l.depth - 1);
    }
    expect(f.limbs.length).toBe(g.nodes.length);
  });

  test("one connected graph still grows several trees, and edges between them are ground roots", () => {
    expect(f.trees.length).toBeGreaterThan(2);
    const root = f.veins.filter((v) => v.kind === "root");
    expect(root.length).toBeGreaterThan(0);
    for (const v of root) expect(f.leaves.get(v.a)!.tree).not.toBe(f.leaves.get(v.b)!.tree);
  });

  test("no tree stands on the lake's side of the cabin and no two crowns overlap", () => {
    for (const t of f.trees) expect(Math.abs(Math.atan2(t.base[0], t.base[2]))).toBeGreaterThanOrEqual(LAKE_ARC - 1e-9);
    for (const a of f.trees) for (const b of f.trees) {
      if (a.index >= b.index) continue;
      expect(Math.hypot(a.base[0] - b.base[0], a.base[2] - b.base[2])).toBeGreaterThan(a.crown + b.crown);
    }
  });

  test("the same graph grows the same forest; duplicate and dangling edges are ignored", () => {
    const again = growForest({ nodes: [...g.nodes].reverse(), edges: [...g.edges, ...g.edges, { from: "demo-1", to: "nope", relation: "x" }] });
    expect([...again.leaves.values()].map((l) => [l.id, l.pos]).sort()).toEqual([...f.leaves.values()].map((l) => [l.id, l.pos]).sort());
  });

  test("an empty graph grows nothing, a lone node grows a sapling", () => {
    expect(growForest({ nodes: [], edges: [] }).trees).toEqual([]);
    const one = growForest({ nodes: [{ id: "a", name: "A", kind: "k", trust: "trusted", count: 1 }], edges: [] });
    expect(one.trees.length).toBe(1);
    expect(one.leaves.get("a")!.parent).toBeNull();
  });
});

describe("eggsFor", () => {
  const f = growForest(demoGraph(140));
  const eggs = eggsFor(f, POOL, []);

  test("hubs and loners hide treasures, not every leaf does, never a suspicious one", () => {
    expect(eggs.length).toBeGreaterThan(10);
    expect(eggs.length).toBeLessThan(f.leaves.size / 2);
    for (const e of eggs) {
      const l = f.leaves.get(e.leaf)!;
      expect(l.trust).not.toBe("suspicious");
      expect(e.why === "hub" ? l.degree >= 3 : l.degree <= 1).toBe(true);
    }
    expect(new Set(eggs.map((e) => e.why))).toEqual(new Set(["hub", "loner"]));
  });

  test("egg ids are stable hashes that never carry the node id", () => {
    expect(eggsFor(f, POOL, []).map((e) => e.id)).toEqual(eggs.map((e) => e.id));
    for (const e of eggs) { expect(e.id).toBe(eggId(e.leaf)); expect(e.id.includes(e.leaf)).toBe(false); }
    expect(new Set(eggs.map((e) => e.id)).size).toBe(eggs.length);
  });

  test("installed worlds add their throwables to the finds", () => {
    const world: KgwPoolItem[] = [{ id: "w:florida:orange", rarity: "rare" }, { id: "w:florida:noodle", rarity: "uncommon" }];
    const mixed = eggsFor(f, POOL, world);
    expect(mixed.some((e) => e.item.startsWith("w:florida:"))).toBe(true);
    expect(mixed.some((e) => e.item.startsWith("p:"))).toBe(true);
  });
});

describe("the save", () => {
  const egg = { id: "eabc123", leaf: "n", item: "p:item-1", rarity: "common" as const, why: "hub" as const, pos: [0, 0, 0] as [number, number, number] };

  test("round trips and falls back to defaults on anything malformed", () => {
    const s = place(collect(DEFAULT_SAVE, egg, 5), egg.id, { x: 1, y: 0.6, z: -1, r: 0.5, s: "table" });
    expect(parseSave(JSON.stringify(s))).toEqual(s);
    expect(parseSave("{nope")).toEqual(DEFAULT_SAVE);
    const bad = parseSave(JSON.stringify({ hue: "red", style: "castle", avatar: "<b>", owned: { "x y": { item: "p:a", at: 1 }, eok: { item: "javascript:1", at: 1 } } }));
    expect(bad).toEqual(DEFAULT_SAVE);
  });

  test("a find is kept once, goes to the chest, and placing moves it out", () => {
    const s1 = collect(DEFAULT_SAVE, egg, 1);
    expect(collect(s1, egg, 2)).toBe(s1);
    expect(inChest(s1)).toEqual([egg.id]);
    expect(inChest(place(s1, egg.id, { x: 0, y: 0.6, z: 0, r: 0, s: "floor" }))).toEqual([]);
  });

  test("a reward is granted once per key, into the chest, under a valid saved id", () => {
    const a = grant(DEFAULT_SAVE, "craft:kg1:pageA", "p:geode", 7);
    expect(inChest(a.save)).toEqual([a.id]);
    expect(a.save.owned[a.id]).toEqual({ item: "p:geode", at: 7, place: null });
    expect(grant(a.save, "craft:kg1:pageA", "p:hourglass", 9).save).toBe(a.save); // the same craft never pays twice
    expect(parseSave(JSON.stringify(a.save))).toEqual(a.save); // the id passes the save's own check
  });

  test("frames keep only known frames and image asset ids; a picture frame holds one, the digital frame a playlist", () => {
    const a = "0123456789abcdef01234567.png", b = "abcdefabcdefabcdefabcdef.jpg", song = "0123456789abcdef01234567.mp3";
    let s = hang(DEFAULT_SAVE, "frame-1", [a, b]);
    expect(s.frames["frame-1"]).toEqual([a]);
    s = hang(s, "digital", [b, a, b, song, "../etc/passwd", "javascript:1"]);
    expect(s.frames.digital).toEqual([b, a]);
    expect(hang(s, "bell", [a])).toBe(s); // not a frame
    expect(hang(s, "frame-1", []).frames["frame-1"]).toBeUndefined(); // taken down
    const back = parseSave(JSON.stringify({ ...s, digitalSec: 30, frames: { ...s.frames, chest: [a], "frame-2": "nope" } }));
    expect(back.frames).toEqual(s.frames);
    expect(back.digitalSec).toBe(30);
    expect(parseSave(JSON.stringify({ digitalSec: 7 })).digitalSec).toBe(DEFAULT_SAVE.digitalSec); // not an offered pace
  });

  test("keeps at most OWNED_MAX finds, the newest", () => {
    const owned = Object.fromEntries(Array.from({ length: OWNED_MAX + 5 }, (_, i) => [`e${i.toString(36)}`, { item: "p:a", at: i, place: null }]));
    const s = parseSave(JSON.stringify({ owned }));
    expect(Object.keys(s.owned).length).toBe(OWNED_MAX);
    expect(s.owned.e0).toBeUndefined();
  });
});

describe("the cabin walk", () => {
  const bounds = { minX: -3, maxX: 3, minZ: -2, maxZ: 2 };
  const table = { minX: 0, maxX: 1, minZ: 0, maxZ: 1 };

  test("a body is pushed out of furniture and kept inside the walls", () => {
    const [x, z] = resolveBody(0.5, 0.5, 0.25, bounds, [table]);
    expect(x < table.minX - 0.24 || x > table.maxX + 0.24 || z < table.minZ - 0.24 || z > table.maxZ + 0.24).toBe(true);
    expect(resolveBody(9, -9, 0.25, bounds, [])).toEqual([3, -2]);
  });

  test("items keep a gap and never stand inside furniture on the floor", () => {
    expect(canPlace({ x: 0.5, y: 0.6, z: 0.5, s: "floor" }, [], [table])).toBe(false);
    expect(canPlace({ x: 2, y: 0.6, z: 1.5, s: "floor" }, [{ x: 2.1, y: 0.6, z: 1.5, r: 0, s: "floor" }], [table])).toBe(false);
    expect(canPlace({ x: 0.5, y: 1.4, z: 0.5, s: "table" }, [], [table])).toBe(true);
  });
});

test("the roster offers the mini Lucid and four figures per usable world", () => {
  const r = avatarRoster([{ key: "florida", label: "Florida" }]);
  expect(r.map((a) => a.id)).toEqual(["lucid", "w:florida:hub", "w:florida:agent", "w:florida:sub-hub", "w:florida:sub-agent"]);
  expect(parseSave(JSON.stringify({ avatar: "w:florida:sub-hub" })).avatar).toBe("w:florida:sub-hub");
});
