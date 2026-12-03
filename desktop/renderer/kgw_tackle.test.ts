// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG10 (ADR-0715): the tackle model: a tolerant save, forging and losing lures, restocks, rods on the rack,
// the five old notes and the Leviathan lure, what each lure kind likes, auto names and the rod's mods.

import { describe, expect, test } from "bun:test";
import { BARE, speciesById } from "./kgw_fishing_model.ts";
import {
  autoLureName, autoRodName, cleanName, CLUES, craftRod, DEFAULT_TACKLE, discardLure, equipLure, equippedLure, equippedRod, equipRod, findClue,
  forgeLure, forgeQuality, grantLure, grantRod, LURE_KINDS, LURE_SWATCHES, lureAffinity, lureMods, LURES_MAX, loseLure, NAME_MAX, NEUTRAL_LURE, PACK_MAX, packSize,
  parseTackle, RACK_MAX, renameLure, renameRod, restockLure, retireRod, ROD_LENGTH_MAX, ROD_LENGTH_MIN, rodMods, SECRET_UNLOCKED_TEXT, STARTER_LURE,
  STARTER_PACK, STARTER_ROD, tackleFor, type ClueId, type LureBuild, type LureDesign, type RodBuild, type RodDesign, type TackleSave,
} from "./kgw_tackle.ts";

const SPOON: LureBuild = { kind: "spoon", body: 0xd4a83a, accent: 0xc0392b, pattern: "stripe", size: "large", hooks: "treble", finish: "metal" };
const LEVI: LureBuild = { kind: "leviathan", body: 0xf2f2ee, accent: 0x2e6db4, pattern: "glitter", size: "large", hooks: "single", finish: "glow" };
const BIG_ROD: RodBuild = { blank: "carbon", lengthM: 3, power: "x-heavy", action: "fast", handle: "wrap", reel: "big-game", color: 0x23252a, wrap: 0xd4a83a };

function forged(r: ReturnType<typeof forgeLure>): { save: TackleSave; id: string } {
  if ("error" in r) throw new Error(r.error);
  return r;
}
function crafted(r: ReturnType<typeof craftRod>): { save: TackleSave; id: string } {
  if ("error" in r) throw new Error(r.error);
  return r;
}
const hex8 = (i: number): string => i.toString(16).padStart(8, "0");
const fresh = (): TackleSave => parseTackle(null);

describe("tables", () => {
  test("eight lure kinds, the Leviathan last and secret; liked species exist and are never monsters", () => {
    expect(LURE_KINDS.length).toBe(8);
    expect(LURE_KINDS[7]?.kind).toBe("leviathan");
    expect(LURE_KINDS.filter((k) => k.secret).map((k) => k.kind)).toEqual(["leviathan"]);
    for (const k of LURE_KINDS) {
      for (const id of k.likes) {
        expect(speciesById(id)).not.toBeNull();
        expect(speciesById(id)?.monster).toBeUndefined();
      }
      expect(`${k.label} ${k.blurb}`).not.toMatch(/[\u2013\u2014]/);
    }
    expect(LURE_SWATCHES.length).toBe(12);
    expect(new Set(LURE_SWATCHES.map((s) => s.id)).size).toBe(12);
    expect(new Set(LURE_SWATCHES.map((s) => s.hex)).size).toBe(12);
  });

  test("five clues in meeting order, riddles without dashes", () => {
    expect(CLUES.map((c) => c.id)).toEqual(["bell-echo", "fire-story", "dock-carving", "book-scrap", "bench-drawer"]);
    for (const c of CLUES) expect(`${c.title} ${c.text}`).not.toMatch(/[\u2013\u2014]/);
    expect(SECRET_UNLOCKED_TEXT).toContain("Leviathan");
  });
});

describe("parseTackle", () => {
  test("junk gives the default save; the default has the starter pack, rod and lure", () => {
    for (const junk of [null, undefined, 42, "junk", "[1,2]", [], true, {}]) expect(parseTackle(junk)).toEqual(DEFAULT_TACKLE);
    expect(DEFAULT_TACKLE.lures).toEqual([STARTER_LURE]);
    expect(DEFAULT_TACKLE.packs).toEqual({ [STARTER_LURE.id]: STARTER_PACK });
    expect(DEFAULT_TACKLE.lure).toBe("lure:starter");
    expect(DEFAULT_TACKLE.rod).toBe("rod:starter");
    expect(equippedRod(DEFAULT_TACKLE)).toBe(STARTER_ROD);
  });

  test("a save survives its JSON", () => {
    let s = forged(forgeLure(fresh(), SPOON, "Gold Flash", 0.8, 1000)).save;
    s = crafted(craftRod(s, BIG_ROD, "Raven Titan", 2000)).save;
    s = findClue(s, "fire-story").save;
    expect(parseTackle(JSON.stringify(s))).toEqual(s);
    expect(parseTackle(JSON.parse(JSON.stringify(s)))).toEqual(s);
  });

  test("missing and bad fields fall back; junk entries are dropped", () => {
    const s = parseTackle({
      lures: [
        { id: `lure:${hex8(1)}`, name: "  Plain\n jig ", build: { kind: "jig" } },
        { id: `lure:${hex8(1)}`, name: "Dupe", build: { kind: "jig" } },
        { id: `lure:${hex8(2)}`, name: "No kind", build: { body: 3 } },
        { id: "lure:Bad id!", name: "Bad id", build: { kind: "fly" } },
        { id: `lure:${hex8(3)}`, name: "", build: { kind: "fly" } },
        { id: `lure:${hex8(4)}`, name: "Secret", build: LEVI },
        "junk",
      ],
      packs: { [`lure:${hex8(1)}`]: 500.7, [STARTER_LURE.id]: -3, nope: 4 },
      rods: [{ id: `rod:${hex8(9)}`, name: "Stick", build: { blank: "graphite", lengthM: 9, color: -1 } }, { id: "rod:starter", name: "x", build: BIG_ROD }],
      lure: "lure:missing",
      rod: `rod:${hex8(9)}`,
      clues: ["bell-echo", "nope", "fire-story", "bell-echo"],
      forged: -2,
    });
    expect(s.lures.map((l) => l.id)).toEqual([STARTER_LURE.id, `lure:${hex8(1)}`]);
    const jig = s.lures[1]!;
    expect(jig.name).toBe("Plain jig");
    expect(jig.build).toEqual({ kind: "jig", body: STARTER_LURE.build.body, accent: STARTER_LURE.build.accent, pattern: "solid", size: "medium", hooks: "single", finish: "matte" });
    expect(jig.quality).toBe(0.5);
    expect(s.packs).toEqual({ [STARTER_LURE.id]: 0, [`lure:${hex8(1)}`]: PACK_MAX });
    expect(s.rods.length).toBe(1);
    expect(s.rods[0]?.build.lengthM).toBe(ROD_LENGTH_MAX);
    expect(s.rods[0]?.build.color).toBe(STARTER_ROD.build.color);
    expect(s.rod).toBe(`rod:${hex8(9)}`);
    expect(s.lure).toBe(STARTER_LURE.id);
    expect(s.clues).toEqual(["bell-echo", "fire-story"]);
    expect(s.secret).toBe(false);
    expect(s.forged).toBe(0);
    // a chosen bare hook stays; an unknown rod falls back to the starter
    const bare = parseTackle({ lure: null, rod: "rod:nope" });
    expect(bare.lure).toBeNull();
    expect(bare.rod).toBe(STARTER_ROD.id);
  });

  test("over-limit lists keep the starter and the newest entries", () => {
    const lures = Array.from({ length: 60 }, (_, i) => ({ id: `lure:${hex8(i + 1)}`, name: `Lure ${i}`, build: SPOON, quality: 0.5, made: i }));
    const rods = Array.from({ length: 20 }, (_, i) => ({ id: `rod:${hex8(i + 1)}`, name: `Rod ${i}`, build: BIG_ROD, made: i }));
    const s = parseTackle({ lures, rods, clues: CLUES.map((c) => c.id), lure: `lure:${hex8(1)}` });
    expect(s.lures.length).toBe(LURES_MAX);
    expect(s.lures[0]?.id).toBe(STARTER_LURE.id);
    expect(s.lures[LURES_MAX - 1]?.id).toBe(`lure:${hex8(60)}`);
    expect(s.rods.length).toBe(RACK_MAX - 1);
    expect(s.rods[RACK_MAX - 2]?.id).toBe(`rod:${hex8(20)}`);
    // the equipped lure was dropped with the oldest: back to the starter
    expect(s.lure).toBe(STARTER_LURE.id);
    expect(s.secret).toBe(true);
    // a starter renamed keeps its name, never its build
    const renamed = parseTackle({ lures: [{ id: STARTER_LURE.id, name: "Lucky Lou", build: SPOON }] });
    expect(renamed.lures[0]).toEqual({ ...STARTER_LURE, name: "Lucky Lou" });
  });
});

describe("lures", () => {
  test("cleanName trims, strips and limits", () => {
    expect(cleanName("  Big \t\u0007 Red  ")).toBe("Big Red");
    expect(cleanName("")).toBeNull();
    expect(cleanName("   ")).toBeNull();
    expect(cleanName("x".repeat(NAME_MAX))).toBe("x".repeat(NAME_MAX));
    expect(cleanName("x".repeat(NAME_MAX + 1))).toBeNull();
  });

  test("forge quality and pack sizes", () => {
    expect(forgeQuality([])).toBe(0);
    expect(forgeQuality([1, 1, 1])).toBe(1);
    expect(forgeQuality([0.5, 2, -1])).toBe(0.5);
    expect(packSize(0)).toBe(3);
    expect(packSize(1)).toBe(6);
    expect(packSize(Number.NaN)).toBe(3);
    for (let q = 0; q <= 1; q += 0.05) {
      expect(packSize(q)).toBeGreaterThanOrEqual(3);
      expect(packSize(q)).toBeLessThanOrEqual(6);
    }
  });

  test("forging adds a design and its pack; refuses a bad name, the locked Leviathan and a full box", () => {
    const s = fresh();
    const { save, id } = forged(forgeLure(s, SPOON, " Gold  Flash ", 1, 500));
    expect(id).toMatch(/^lure:[0-9a-f]{8}$/);
    expect(save.lures[save.lures.length - 1]).toEqual({ id, name: "Gold Flash", build: SPOON, quality: 1, made: 500 });
    expect(save.packs[id]).toBe(6);
    expect(save.forged).toBe(1);
    // the starter still has lures: it stays equipped
    expect(save.lure).toBe(STARTER_LURE.id);
    // the same design again gets its own id
    expect(forged(forgeLure(save, SPOON, "Gold Flash", 1, 500)).id).not.toBe(id);

    expect(forgeLure(s, SPOON, "  ", 0.5, 1)).toHaveProperty("error");
    expect(forgeLure(s, SPOON, "y".repeat(NAME_MAX + 1), 0.5, 1)).toHaveProperty("error");
    expect(forgeLure(s, LEVI, "Deep Caller", 1, 1)).toHaveProperty("error");
    const full = parseTackle({ lures: Array.from({ length: LURES_MAX }, (_, i) => ({ id: `lure:${hex8(i + 1)}`, name: `L${i}`, build: SPOON })) });
    expect(full.lures.length).toBe(LURES_MAX);
    expect(forgeLure(full, SPOON, "One more", 0.5, 1)).toHaveProperty("error");
  });

  test("losing lures down to zero leaves a bare hook; a restock brings the lure back", () => {
    let s = fresh();
    for (let left = STARTER_PACK - 1; left >= 0; left--) {
      const r = loseLure(s);
      expect(r.lost?.id).toBe(STARTER_LURE.id);
      expect(r.left).toBe(left);
      s = r.save;
    }
    expect(s.packs[STARTER_LURE.id]).toBe(0);
    expect(s.lures[0]).toEqual(STARTER_LURE);
    expect(equippedLure(s)).toBeNull();
    const none = loseLure(s);
    expect(none.lost).toBeNull();
    expect(none.save).toBe(s);
    const tk = tackleFor(s);
    expect(tk.lure).toBeNull();
    expect(tk.mods).toEqual(NEUTRAL_LURE);
    expect(tk.rod).toEqual(rodMods(STARTER_ROD.build));

    const r = restockLure(s, STARTER_LURE.id, 0);
    if ("error" in r) throw new Error(r.error);
    expect(r.added).toBe(3);
    expect(r.save.forged).toBe(1);
    expect(equippedLure(r.save)).toEqual({ design: STARTER_LURE, count: 3 });
    expect(tackleFor(r.save).lure).toBe("spinner");
    expect(restockLure(s, "lure:nope", 1)).toHaveProperty("error");
    const brim = parseTackle({ packs: { [STARTER_LURE.id]: PACK_MAX } });
    expect(restockLure(brim, STARTER_LURE.id, 1)).toHaveProperty("error");
    const near = parseTackle({ packs: { [STARTER_LURE.id]: PACK_MAX - 1 } });
    const top = restockLure(near, STARTER_LURE.id, 1);
    expect("error" in top ? -1 : top.added).toBe(1);

    // forging with nothing usable equips the new lure
    const { save, id } = forged(forgeLure(s, SPOON, "Gold Flash", 0.4, 9));
    expect(save.lure).toBe(id);
    expect(tackleFor(save).lure).toBe("spoon");
  });

  test("rename, equip and discard", () => {
    const { save, id } = forged(forgeLure(fresh(), SPOON, "Gold Flash", 0.5, 1));
    const renamed = renameLure(save, id, "  Sunny ");
    if ("error" in renamed) throw new Error(renamed.error);
    expect(renamed.lures.find((l) => l.id === id)?.name).toBe("Sunny");
    expect(renameLure(save, id, "")).toHaveProperty("error");
    expect(renameLure(save, "lure:nope", "Fine")).toHaveProperty("error");

    const eq = equipLure(save, id);
    expect(eq.lure).toBe(id);
    expect(equippedLure(eq)?.count).toBe(5);
    expect(equipLure(eq, "lure:nope")).toBe(eq);
    expect(equipLure(eq, null).lure).toBeNull();
    expect(equippedLure(equipLure(eq, null))).toBeNull();

    const gone = discardLure(eq, id);
    expect(gone.lures.some((l) => l.id === id)).toBe(false);
    expect(gone.packs[id]).toBeUndefined();
    expect(gone.lure).toBe(STARTER_LURE.id);
    expect(discardLure(eq, STARTER_LURE.id)).toBe(eq);
  });

  test("lure mods follow the size, hooks, finish and quality", () => {
    expect(lureMods(null, 1)).toEqual(NEUTRAL_LURE);
    const big = lureMods(SPOON, 1);
    expect(big.waitK).toBe(1.25);
    expect(big.sizeBias).toBe(0.3);
    expect(big.rareBias).toBeCloseTo(0.2, 9);
    expect(big.biteWindowK).toBeCloseTo(1.3 * 1.2, 9);
    expect(big.snapK).toBe(1);
    const small = lureMods({ ...SPOON, size: "small", hooks: "weedless", finish: "glow" }, 0);
    expect(small.waitK).toBe(0.8);
    expect(small.sizeBias).toBe(-0.25);
    expect(small.snapK).toBe(1.15);
    expect(small.glow).toBe(true);
    expect(small.biteWindowK).toBeCloseTo(0.9, 9);
    const odd = lureMods(SPOON, Number.NaN);
    for (const v of [odd.waitK, odd.biteWindowK, odd.sizeBias, odd.rareBias, odd.snapK]) expect(Number.isFinite(v)).toBe(true);
  });

  test("lure affinity: liked 3, else 1, legendary 1.5, monsters only for the Leviathan", () => {
    expect(lureAffinity("spinner", "largemouth-bass")).toBe(3);
    expect(lureAffinity("spinner", "bluegill")).toBe(1);
    expect(lureAffinity("fly", "bonefish")).toBe(3);
    expect(lureAffinity(null, "bluegill")).toBe(1);
    for (const kind of ["spinner", "crankbait", "spoon", "jig", "popper", "soft-worm", "fly"] as const) {
      for (const legend of ["old-moss", "spring-ghost", "moon-marlin"]) expect(lureAffinity(kind, legend)).toBe(1.5);
      for (const m of ["king-gator", "goliath-grouper", "tiger-shark", "loch-ness"]) expect(lureAffinity(kind, m)).toBe(0);
    }
    expect(lureAffinity(null, "loch-ness")).toBe(0);
    expect(lureAffinity("leviathan", "loch-ness")).toBeGreaterThan(0);
    expect(lureAffinity("leviathan", "old-moss")).toBe(1);
  });
});

describe("auto names", () => {
  test("deterministic per build, a reroll changes it, never too long", () => {
    expect(autoLureName(SPOON)).toBe(autoLureName({ ...SPOON }));
    expect(autoLureName(SPOON, 0)).toBe(autoLureName(SPOON));
    expect(autoLureName(SPOON, 1)).not.toBe(autoLureName(SPOON, 0));
    expect(autoLureName(SPOON, 7)).toBe(autoLureName(SPOON, 7));
    expect(autoLureName(SPOON).split(" ").length).toBe(3);
    expect(autoRodName(BIG_ROD)).toBe(autoRodName({ ...BIG_ROD }));
    expect(autoRodName(BIG_ROD, 1)).not.toBe(autoRodName(BIG_ROD, 0));
    expect(autoRodName(STARTER_ROD.build).split(" ").length).toBeGreaterThanOrEqual(3);
    for (const k of LURE_KINDS) {
      for (const sw of LURE_SWATCHES) {
        for (let n = 0; n < 40; n += 3) {
          const name = autoLureName({ ...SPOON, kind: k.kind, body: sw.hex }, n);
          expect(cleanName(name)).toBe(name);
        }
      }
    }
    for (const blank of ["bamboo", "fiberglass", "graphite", "carbon", "driftwood"] as const) {
      for (const power of ["light", "medium", "heavy", "x-heavy"] as const) {
        for (let n = 0; n < 40; n += 5) {
          const name = autoRodName({ ...BIG_ROD, blank, power }, n);
          expect(cleanName(name)).toBe(name);
        }
      }
    }
  });
});

describe("rods", () => {
  test("rod mods stay in range and follow power, reel, blank and length", () => {
    for (const blank of ["bamboo", "fiberglass", "graphite", "carbon", "driftwood"] as const) {
      for (const action of ["slow", "moderate", "fast"] as const) {
        for (const lengthM of [ROD_LENGTH_MIN, 2.7, ROD_LENGTH_MAX, 0, 99, Number.NaN]) {
          const m = rodMods({ ...BIG_ROD, blank, action, lengthM });
          expect(m.castK).toBeGreaterThanOrEqual(0.75 - 1e-9);
          expect(m.castK).toBeLessThanOrEqual(1.35 + 1e-9);
          expect(m.reelK).toBeGreaterThanOrEqual(0.85);
          expect(m.reelK).toBeLessThanOrEqual(1.3 + 1e-9);
          expect(m.maxLb).toBeGreaterThan(0);
        }
      }
    }
    const plain: RodBuild = { blank: "graphite", lengthM: ROD_LENGTH_MIN, power: "light", action: "moderate", handle: "cork", reel: "spinning", color: 0, wrap: 0 };
    expect(rodMods(plain)).toEqual({ castK: 0.85, tensionK: 1.15, reelK: 1, maxLb: 25 });
    expect(rodMods({ ...plain, lengthM: ROD_LENGTH_MAX }).castK).toBeCloseTo(1.3, 9);
    expect(rodMods({ ...plain, power: "medium" }).maxLb).toBe(80);
    expect(rodMods({ ...plain, power: "heavy" }).tensionK).toBe(0.85);
    expect(rodMods({ ...plain, power: "x-heavy" }).maxLb).toBe(400);
    expect(rodMods({ ...plain, power: "x-heavy", reel: "baitcast" }).maxLb).toBe(5000);
    expect(rodMods({ ...plain, power: "x-heavy", reel: "big-game", blank: "driftwood" }).maxLb).toBe(4000);
    expect(rodMods({ ...plain, blank: "carbon", reel: "big-game" }).reelK).toBeCloseTo(1.3, 9);
    expect(rodMods(BIG_ROD).maxLb).toBeGreaterThanOrEqual(4800);
    const starter = rodMods(STARTER_ROD.build);
    expect(STARTER_ROD.build.power).toBe("medium");
    expect(starter.tensionK).toBe(1);
    expect(starter.maxLb).toBe(80);
  });

  test("crafting fills the rack to RACK_MAX; rename, equip and retire", () => {
    let s = fresh();
    const ids: string[] = [];
    for (let i = 0; i < RACK_MAX - 1; i++) {
      const r = crafted(craftRod(s, BIG_ROD, `Rod ${i}`, i));
      ids.push(r.id);
      s = r.save;
    }
    expect(s.rods.length).toBe(RACK_MAX - 1);
    expect(new Set(ids).size).toBe(RACK_MAX - 1);
    expect(craftRod(s, BIG_ROD, "One too many", 99)).toHaveProperty("error");
    expect(craftRod(fresh(), BIG_ROD, "", 1)).toHaveProperty("error");
    // crafting does not equip
    expect(s.rod).toBe(STARTER_ROD.id);

    const id = ids[3]!;
    s = equipRod(s, id);
    expect(equippedRod(s).id).toBe(id);
    expect(tackleFor(s).rod).toEqual(rodMods(BIG_ROD));
    expect(equipRod(s, "rod:nope")).toBe(s);

    const renamed = renameRod(s, id, "Big Bertha");
    if ("error" in renamed) throw new Error(renamed.error);
    expect(equippedRod(renamed).name).toBe("Big Bertha");
    expect(renameRod(s, STARTER_ROD.id, "New")).toHaveProperty("error");
    expect(renameRod(s, id, "\n")).toHaveProperty("error");

    const retired = retireRod(s, id);
    expect(retired.rods.length).toBe(RACK_MAX - 2);
    expect(retired.rod).toBe(STARTER_ROD.id);
    expect(equippedRod(retired)).toBe(STARTER_ROD);
    expect(retireRod(s, STARTER_ROD.id)).toBe(s);
    // a free slot again
    expect(craftRod(retired, BIG_ROD, "Again", 100)).not.toHaveProperty("error");
  });
});

describe("clues and the Leviathan lure", () => {
  test("clues are kept in order and unlock the secret exactly at five", () => {
    let s = fresh();
    const order: ClueId[] = ["bench-drawer", "dock-carving", "bell-echo", "book-scrap", "fire-story"];
    order.forEach((id, i) => {
      const r = findClue(s, id);
      expect(r.fresh).toBe(true);
      expect(r.unlocked).toBe(i === 4);
      expect(r.save.secret).toBe(i === 4);
      s = r.save;
      const again = findClue(s, id);
      expect(again.fresh).toBe(false);
      expect(again.unlocked).toBe(false);
      expect(again.save).toBe(s);
    });
    expect(s.clues).toEqual(CLUES.map((c) => c.id));

    const { save, id } = forged(forgeLure(s, LEVI, "Deep Caller", 0.2, 7));
    expect(save.packs[id]).toBe(1);
    const lev = tackleFor(equipLure(save, id));
    expect(lev.lure).toBe("leviathan");
    expect(lev.mods.glow).toBe(true);
    const more = restockLure(save, id, 1);
    expect("error" in more ? -1 : more.added).toBe(1);
  });

  test("tackleFor matches BARE's shape", () => {
    const tk = tackleFor(fresh());
    expect(Object.keys(tk).sort()).toEqual(Object.keys(BARE).sort());
    expect(Object.keys(tk.mods).sort()).toEqual(Object.keys(BARE.mods).sort());
    expect(Object.keys(tk.rod).sort()).toEqual(Object.keys(BARE.rod).sort());
  });
});

describe("P-WORLDS.KG11: granted tackle and forge perks", () => {
  const TIER_LURE: LureDesign = { id: "lure:tier-angler", name: "Angler's Pride", build: SPOON, quality: 0.9, made: 50 };
  const CACHE_LURE: LureDesign = { id: "lure:cache-1a2b3c4d", name: "Cache Twirler", build: { ...SPOON, kind: "spinner" }, quality: 0.4, made: 60 };
  const TIER_ROD: RodDesign = { id: "rod:tier-legend", name: "Legend Pole", build: BIG_ROD, made: 70 };

  test("grantLure adds a design once with a clamped pack; refuses a full box, junk and a locked Leviathan", () => {
    const g = grantLure(fresh(), TIER_LURE, 4);
    expect(g.fresh).toBe(true);
    expect(g.save.lures[g.save.lures.length - 1]).toEqual(TIER_LURE);
    expect(g.save.packs[TIER_LURE.id]).toBe(4);
    expect(g.save.forged).toBe(0);
    // the starter still has lures: it stays equipped
    expect(g.save.lure).toBe(STARTER_LURE.id);
    const again = grantLure(g.save, { ...TIER_LURE, name: "Other" }, 9);
    expect(again.fresh).toBe(false);
    expect(again.save).toBe(g.save);
    expect(grantLure(fresh(), STARTER_LURE, 5).fresh).toBe(false);

    expect(grantLure(fresh(), CACHE_LURE, 0).save.packs[CACHE_LURE.id]).toBe(1);
    expect(grantLure(fresh(), CACHE_LURE, 500).save.packs[CACHE_LURE.id]).toBe(PACK_MAX);
    expect(grantLure(fresh(), CACHE_LURE, Number.NaN).save.packs[CACHE_LURE.id]).toBe(1);

    const full = parseTackle({ lures: Array.from({ length: LURES_MAX }, (_, i) => ({ id: `lure:${hex8(i + 1)}`, name: `L${i}`, build: SPOON })) });
    const refused = grantLure(full, TIER_LURE, 3);
    expect(refused.fresh).toBe(false);
    expect(refused.save).toBe(full);

    expect(grantLure(fresh(), { ...TIER_LURE, id: "lure:Bad id" }, 3).fresh).toBe(false);
    expect(grantLure(fresh(), { ...TIER_LURE, name: "  " }, 3).fresh).toBe(false);
    const lev: LureDesign = { id: "lure:tier-deep", name: "Deep Gift", build: LEVI, quality: 1, made: 0 };
    expect(grantLure(fresh(), lev, 1).fresh).toBe(false);
    expect(grantLure({ ...fresh(), secret: true }, lev, 2).save.packs[lev.id]).toBe(2);

    // with nothing usable equipped, the gift is equipped
    let empty = fresh();
    for (let i = 0; i < STARTER_PACK; i++) empty = loseLure(empty).save;
    expect(grantLure(empty, CACHE_LURE, 3).save.lure).toBe(CACHE_LURE.id);
  });

  test("grantRod adds a rod once; a full rack is an error", () => {
    const g = grantRod(fresh(), TIER_ROD);
    if ("error" in g) throw new Error(g.error);
    expect(g.fresh).toBe(true);
    expect(g.save.rods).toEqual([TIER_ROD]);
    expect(g.save.rod).toBe(STARTER_ROD.id);
    const again = grantRod(g.save, TIER_ROD);
    expect("error" in again ? null : again.fresh).toBe(false);
    expect("error" in again ? null : again.save).toBe(g.save);
    const starter = grantRod(fresh(), STARTER_ROD);
    expect("error" in starter ? null : starter.fresh).toBe(false);

    let s = fresh();
    for (let i = 0; i < RACK_MAX - 1; i++) s = crafted(craftRod(s, BIG_ROD, `Rod ${i}`, i)).save;
    expect(grantRod(s, TIER_ROD)).toHaveProperty("error");
    expect(grantRod(fresh(), { ...TIER_ROD, id: "rod:" })).toHaveProperty("error");
    expect(grantRod(fresh(), { ...TIER_ROD, id: "rod:cache-9", name: "" })).toHaveProperty("error");
  });

  test("granted ids survive parseTackle", () => {
    let s = grantLure(fresh(), TIER_LURE, 4).save;
    s = grantLure(s, CACHE_LURE, 2).save;
    const r = grantRod(s, { ...TIER_ROD, id: "rod:cache-1a2b3c4d" });
    if ("error" in r) throw new Error(r.error);
    s = equipRod(equipLure(r.save, CACHE_LURE.id), "rod:cache-1a2b3c4d");
    const back = parseTackle(JSON.stringify(s));
    expect(back).toEqual(s);
    expect(back.lure).toBe(CACHE_LURE.id);
    expect(back.rod).toBe("rod:cache-1a2b3c4d");
    // the starter rod id is never a crafted rod
    expect(parseTackle({ rods: [{ id: "rod:starter", name: "Fake", build: BIG_ROD }] }).rods).toEqual([]);
  });

  test("forge and restock perks: bonus lures and a bigger Leviathan pack, capped at PACK_MAX", () => {
    const a = forged(forgeLure(fresh(), SPOON, "Gold Flash", 1, 1, { bonus: 1 }));
    expect(a.save.packs[a.id]).toBe(7);
    const none = forged(forgeLure(fresh(), SPOON, "Gold Flash", 0, 1, {}));
    expect(none.save.packs[none.id]).toBe(3);
    const huge = forged(forgeLure(fresh(), SPOON, "Gold Flash", 1, 1, { bonus: 500 }));
    expect(huge.save.packs[huge.id]).toBe(PACK_MAX);
    const junk = forged(forgeLure(fresh(), SPOON, "Gold Flash", 1, 1, { bonus: -4, leviathanPack: Number.NaN }));
    expect(junk.save.packs[junk.id]).toBe(6);

    const secret = { ...fresh(), secret: true };
    const lev = forged(forgeLure(secret, LEVI, "Deep Caller", 0, 1, { bonus: 3, leviathanPack: 2 }));
    expect(lev.save.packs[lev.id]).toBe(2);
    const more = restockLure(lev.save, lev.id, 0, { leviathanPack: 2 });
    expect("error" in more ? -1 : more.added).toBe(2);
    const plain = restockLure(lev.save, lev.id, 0);
    expect("error" in plain ? -1 : plain.added).toBe(1);

    const r = restockLure(a.save, a.id, 0, { bonus: 1 });
    expect("error" in r ? -1 : r.added).toBe(4);
    const near = parseTackle({ packs: { [STARTER_LURE.id]: PACK_MAX - 2 } });
    const top = restockLure(near, STARTER_LURE.id, 1, { bonus: 1 });
    expect("error" in top ? -1 : top.added).toBe(2);
  });
});
