// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG1 (ADR-0705): the Knowledge World's pure model: the forest a graph grows, the treasures it hides, the
// saved collection and the cabin walk.

import { describe, expect, test } from "bun:test";
import {
  avatarRoster, canPlace, collect, DEFAULT_SAVE, demoGraph, eggId, eggsFor, grant, growForest, hang, inChest, ISLAND, islandShore, LAKE_ARC, MAX_TREES,
  OWNED_MAX, palmForest, parseSave, place, placeTrees, resolveBody, type KgwPoolItem, type KgwTree,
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

describe("palmForest (P-WORLDS.KG6)", () => {
  const g = demoGraph(140);
  const f = growForest(g);
  const p = palmForest(f);

  test("the same trees, leaves, limbs and veins, re-laid on palms, with no prop roots", () => {
    const tree = (t: KgwTree): unknown[] => [t.index, t.root, t.base, t.crown, t.size];
    expect(p.trees.map(tree)).toEqual(f.trees.map(tree));
    expect([...p.leaves.keys()]).toEqual([...f.leaves.keys()]);
    for (const l of p.leaves.values()) {
      const o = f.leaves.get(l.id)!;
      expect({ ...l, pos: o.pos }).toEqual(o);
    }
    expect(p.limbs.map((l) => [l.child, l.tree, l.load])).toEqual(f.limbs.map((l) => [l.child, l.tree, l.load]));
    for (const l of p.limbs) {
      const leaf = p.leaves.get(l.child)!;
      expect(l.to).toEqual(leaf.pos);
      expect(l.from).toEqual(leaf.parent ? p.leaves.get(leaf.parent)!.pos : p.trees[l.tree]!.top);
      expect(l.shape === "crown").toBe(leaf.parent === null);
    }
    expect(p.veins).toEqual(f.veins);
    expect(p.roots).toEqual([]);
  });

  test("each crown root glows over a palm at its tree's base; big subtrees get palms of their own", () => {
    for (const t of p.trees) {
      const main = p.palms!.find((m) => m.head === t.root)!;
      expect(main.base).toEqual(t.base);
      expect(main.top).toEqual(t.top);
      expect(main.heart).toEqual(p.leaves.get(t.root)!.pos);
      expect(main.fronds.length).toBeGreaterThanOrEqual(7);
    }
    expect(p.palms!.length).toBeGreaterThan(p.trees.length);
    for (const m of p.palms!) {
      const t = p.trees[m.tree]!;
      expect(Math.hypot(m.base[0] - t.base[0], m.base[2] - t.base[2])).toBeLessThanOrEqual(t.crown * 0.95);
      expect(islandShore(m.base[0], m.base[2])).toBeGreaterThan(ISLAND.beachWidth / 3);
    }
  });

  test("every leaf hangs in the open: 0.35 m apart, 2.5 to 14 m up, over the island", () => {
    for (const forest of [p, palmForest(growForest(demoGraph(600)))]) {
      const all = [...forest.leaves.values()];
      for (const l of all) {
        expect(l.pos[1]).toBeGreaterThanOrEqual(2.5);
        expect(l.pos[1]).toBeLessThanOrEqual(14);
        expect(islandShore(l.pos[0], l.pos[2])).toBeGreaterThan(0);
      }
      let closest = Infinity;
      for (let i = 0; i < all.length; i++) for (let j = i + 1; j < all.length; j++) {
        const a = all[i]!.pos, b = all[j]!.pos;
        closest = Math.min(closest, Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]));
      }
      expect(closest).toBeGreaterThanOrEqual(0.35);
    }
  });

  test("the same graph grows the same palms", () => {
    expect(palmForest(f)).toEqual(p);
    const again = palmForest(growForest({ nodes: [...g.nodes].reverse(), edges: g.edges }));
    expect([...again.leaves.values()].map((l) => [l.id, l.pos]).sort()).toEqual([...p.leaves.values()].map((l) => [l.id, l.pos]).sort());
  });

  test("the island leaves a beach past the outermost ring of the biggest crowns, and the bay in front stays open", () => {
    for (const crown of [3, 6, 11.5]) {
      for (const b of placeTrees(Array.from({ length: MAX_TREES }, () => crown))) {
        expect(islandShore(b[0], b[2])).toBeGreaterThanOrEqual(crown + ISLAND.beachWidth / 2);
      }
    }
    expect(islandShore(0, 0)).toBeGreaterThan(ISLAND.beachWidth); // the house
    expect(islandShore(ISLAND.pier.x, ISLAND.pier.z0)).toBeGreaterThan(0); // the pier starts on the sand
    expect(islandShore(ISLAND.pier.x, ISLAND.pier.z1)).toBeLessThan(0); // and ends over the bay
    expect(islandShore(0, 90)).toBeLessThan(0); // the bay opens to the sea
  });

  test("the save keeps the island style", () => {
    expect(parseSave(JSON.stringify({ style: "island" })).style).toBe("island");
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
