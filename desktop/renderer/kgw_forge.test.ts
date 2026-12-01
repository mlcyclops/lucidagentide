// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { describe, expect, test } from "bun:test";
import { forge, forgeRarity } from "./kgw_forge.ts";
import { DEFAULT_SAVE, inChest, parseSave, type KgwPoolItem, type KgwSave } from "./kgw_model.ts";
import type { KgwRarity } from "./kgw_parts.ts";

const POOL: KgwPoolItem[] = [
  ...["a", "b", "c", "d"].map((x) => ({ id: `p:common-${x}`, rarity: "common" as const })),
  ...["a", "b", "c"].map((x) => ({ id: `p:uncommon-${x}`, rarity: "uncommon" as const })),
  ...["a", "b"].map((x) => ({ id: `p:rare-${x}`, rarity: "rare" as const })),
  { id: "p:legendary-a", rarity: "legendary" },
];
const rarityOf = (item: string): KgwRarity | null => POOL.find((p) => p.id === item)?.rarity ?? null;
const owning = (items: Record<string, string>, placed: string[] = []): KgwSave => ({
  ...DEFAULT_SAVE,
  owned: Object.fromEntries(Object.entries(items).map(([id, item], i) => [id, { item, at: i, place: placed.includes(id) ? { x: 0, y: 0.6, z: 0, r: 0, s: "floor" as const } : null }])),
});

describe("the forge", () => {
  test("three of a rarity forge one tier up; a mix forges as rare as the best", () => {
    expect(forgeRarity(["common", "common", "common"])).toBe("uncommon");
    expect(forgeRarity(["rare", "rare", "rare"])).toBe("legendary");
    expect(forgeRarity(["legendary", "legendary", "legendary"])).toBe("legendary");
    expect(forgeRarity(["common", "rare", "common"])).toBe("rare");
  });

  test("uses up the inputs, adds one find to the chest, the same inputs always forge the same thing", () => {
    const s = owning({ e1: "p:common-a", e2: "p:common-b", e3: "p:common-c", e4: "p:uncommon-a" });
    const r = forge(s, ["e1", "e2", "e3"], POOL, rarityOf, 99);
    if ("error" in r) throw new Error(r.error);
    expect(r.rarity).toBe("uncommon");
    expect(r.item).not.toBe("p:uncommon-a"); // prefers a find not owned yet
    expect(Object.keys(r.save.owned).sort()).toEqual(["e4", r.id].sort());
    expect(inChest(r.save)).toContain(r.id);
    expect(parseSave(JSON.stringify(r.save)).owned[r.id]?.item).toBe(r.item); // the new id passes the save's check
    const again = forge(s, ["e3", "e1", "e2"], POOL, rarityOf, 5);
    expect("error" in again ? null : again.item).toBe(r.item);
  });

  test("refuses with words: too few, repeats, a placed find, an unknown item, nothing of that rarity", () => {
    const s = owning({ e1: "p:common-a", e2: "p:common-b", e3: "p:common-c", e5: "p:mystery" }, ["e3"]);
    expect(forge(s, ["e1", "e2"], POOL, rarityOf, 1)).toHaveProperty("error");
    expect(forge(s, ["e1", "e1", "e2"], POOL, rarityOf, 1)).toHaveProperty("error");
    expect(forge(s, ["e1", "e2", "e3"], POOL, rarityOf, 1)).toEqual({ error: "Take it down from the cabin first: only finds in the chest can be forged." });
    expect(forge(s, ["e1", "e2", "e5"], POOL, rarityOf, 1)).toEqual({ error: "One of those finds cannot be forged." });
    expect(forge(s, ["e1", "e2", "nope"], POOL, rarityOf, 1)).toEqual({ error: "One of those finds is not yours any more." });
    expect(forge(owning({ e1: "p:common-a", e2: "p:common-b", e3: "p:common-c" }), ["e1", "e2", "e3"], POOL.filter((p) => p.rarity !== "uncommon"), rarityOf, 1)).toHaveProperty("error");
  });
});
