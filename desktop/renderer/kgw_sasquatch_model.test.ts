// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG19 (ADR-0734): the Sasquatch's pure half: the seeded sightings (rare, sooner while hunting), its run
// against the avatar's, arrows that never hurt it, the theft (only what exists, at most two) and the warning, the
// stash handed back at the fire once a Leviathan-class catch made it a friend, no shake with motion off, paths that
// keep out of the house and the lake, and the tolerant save.

import { describe, expect, test } from "bun:test";
import type { LarderItem } from "./kgw_camp_types.ts";
import { MONSTERS, STYLES } from "./kgw_fishing_model.ts";
import {
  arrowTest, AVATAR_RUN_MAX, befriend, DEFAULT_SASQUATCH, faceOf, forceSasquatch, HUNT_FIRST_MAX, LOOT_MAX, newSasquatch, parseSasquatch, pickLoot,
  planTo, REACT_S, SASQUATCH_KEY, shakeOf, shareMeal, shotAt, SIGHT_MIN, sqRand, sqRunSpeed, SQ_RUN_K, STAGE_COS_LOOSE, STAGE_RUN_SIDE, startleOf, stashLoot, STASH_MAX, stepSasquatch,
  STOMP_THUDS, type SasquatchSave, type SqEventKind, type SqLoot, type SqPlace, type SqSim, type SqWorld,
} from "./kgw_sasquatch_model.ts";

const DT = 0.05;
const LAKE = { cx: 0, cz: 21, rx: 13, rz: 8.5 };
const HOUSE = { minX: -4.2, maxX: 5.6, minZ: -3.4, maxZ: 5.8 };
const inLake = (x: number, z: number): boolean => Math.hypot((x - LAKE.cx) / LAKE.rx, (z - LAKE.cz) / LAKE.rz) < 1;
const inHouse = (x: number, z: number): boolean => x > HOUSE.minX && x < HOUSE.maxX && z > HOUSE.minZ && z < HOUSE.maxZ;

const PLACE: SqPlace = {
  cover: [{ x: -10, z: -15, r: 1 }, { x: 10, z: -15, r: 1 }, { x: 0, z: -24, r: 1.2 }, { x: -14, z: -4, r: 0.9 }, { x: -4.8, z: -4, r: 0 }, { x: 6.2, z: -4, r: 0 }],
  edges: Array.from({ length: 12 }, (_, i) => ({ x: Math.sin((i / 12) * Math.PI * 2) * 38, z: Math.cos((i / 12) * Math.PI * 2) * 38 - 4 })).filter((p) => !inLake(p.x, p.z)),
  shore: [{ x: -9, z: 14.5, yaw: 0.5 }, { x: 9, z: 14.5, yaw: -0.5 }],
  house: HOUSE,
  walls: [{ x: 0, z: -4.2, yaw: Math.PI }, { x: -5, z: 0, yaw: Math.PI / 2 }],
  door: { x: 0, z: 6.4, yaw: Math.PI },
  sign: { x: 1.8, z: 6.6, yaw: Math.PI },
  seat: { x: -5.6, z: 6.3, yaw: 0, y: 0.45 },
  water: LAKE,
  land: (x, z) => !inLake(x, z) && Math.hypot(x, z) < 42,
};

const world = (o: Partial<SqWorld> = {}): SqWorld => ({
  ax: 0, az: -10, inCabin: false, hunting: false, avatarRun: 4, camX: 0, camZ: -4, fwdX: 0, fwdZ: -1, fireLit: false, spitFood: false, ...o,
});

const sim = (seed = 7, save: SasquatchSave = DEFAULT_SASQUATCH): SqSim => newSasquatch(PLACE, save, sqRand(seed));

/** Step for `secs`, collecting (clock, kind) of every event but steps. */
function run(s: SqSim, secs: number, w: SqWorld, log: [number, SqEventKind][] = []): [number, SqEventKind][] {
  for (let t = 0; t < secs; t += DT) {
    const n = stepSasquatch(s, DT, w);
    for (let i = 0; i < n; i++) if (s.ev[i]!.kind !== "step") log.push([Math.round(s.clock * 100) / 100, s.ev[i]!.kind]);
  }
  return log;
}

/** Step until an event of `kind` (true) or `secs` pass (false). */
function until(s: SqSim, kind: SqEventKind, secs: number, w: SqWorld): SqLoot[] | true | false {
  for (let t = 0; t < secs; t += DT) {
    const n = stepSasquatch(s, DT, w);
    for (let i = 0; i < n; i++) if (s.ev[i]!.kind === kind) return s.ev[i]!.loot ? [...s.ev[i]!.loot!] : true;
  }
  return false;
}

const FOOD: LarderItem = { id: "kfood1", kind: "fish", species: "bluegill", name: "Bluegill", lb: 1.2, rarity: "common", style: "florida", at: 5 };

describe("sightings", () => {
  test("the same seed replays the same sightings; they are minutes apart", () => {
    const a = run(sim(11), 2400, world()), b = run(sim(11), 2400, world());
    expect(a).toEqual(b);
    const appears = a.filter((e) => e[1] === "appear").map((e) => e[0]);
    expect(appears.length).toBeGreaterThan(2);
    for (let i = 0; i < a.length; i++) {
      if (a[i]![1] !== "hide") continue;
      const next = a.slice(i + 1).find((e) => e[1] === "appear");
      if (next) expect(next[0] - a[i]![0]).toBeGreaterThanOrEqual(SIGHT_MIN - 0.1);
    }
    expect(run(sim(12), 2400, world())).not.toEqual(a);
  });

  test("a hunting trip brings the first sighting within seconds", () => {
    const s = sim(3);
    const log = run(s, HUNT_FIRST_MAX + 1, world({ hunting: true }));
    expect(log.some((e) => e[1] === "appear")).toBe(true);
  });

  test("it runs at SQ_RUN_K times the fastest avatar run, so it outruns every avatar", () => {
    expect(sqRunSpeed(4.56)).toBeCloseTo(SQ_RUN_K * 4.56, 9);
    expect(sqRunSpeed(1.9)).toBeCloseTo(SQ_RUN_K * AVATAR_RUN_MAX, 9); // a small figure's run: still 1.1x the fastest
    expect(sqRunSpeed(Number.NaN)).toBeCloseTo(SQ_RUN_K * AVATAR_RUN_MAX, 9);
    for (const avatarRun of [1.9, 3.2, AVATAR_RUN_MAX]) {
      const s = sim(5);
      const w = world({ avatarRun });
      expect(forceSasquatch(s, "run", w)).toBe(true);
      let top = 0;
      for (let i = 0; i < 20; i++) { stepSasquatch(s, DT, w); if (s.state === "run") top = Math.max(top, s.speed); }
      expect(top).toBeCloseTo(sqRunSpeed(avatarRun), 3);
      expect(top / avatarRun).toBeGreaterThanOrEqual(SQ_RUN_K - 1e-9);
    }
  });

  test("running leaves prints and step events", () => {
    const s = sim(5);
    const w = world();
    forceSasquatch(s, "run", w);
    const log: SqEventKind[] = [];
    for (let i = 0; i < 60; i++) { const n = stepSasquatch(s, DT, w); for (let k = 0; k < n; k++) log.push(s.ev[k]!.kind); }
    expect(log.filter((k) => k === "step").length).toBeGreaterThan(4);
    expect(s.printN).toBeGreaterThan(4);
  });

  test("paths keep out of the house and the lake", () => {
    const s = sim(9);
    for (const [x0, z0, x1, z1] of [[0, -12, 0, 12], [-20, 21, 20, 21], [-8, 0, 9, 3], [3, -20, -6, 9]] as const) {
      s.x = x0; s.z = z0;
      planTo(s, x1, z1);
      expect(s.pathN).toBeGreaterThan(0);
      s.state = "run";
      s.after = "hide";
      for (let i = 0; i < 400 && s.state === "run"; i++) {
        stepSasquatch(s, DT, world({ ax: 200, az: 200 }));
        expect(inHouse(s.x, s.z)).toBe(false);
        expect(inLake(s.x, s.z)).toBe(false);
      }
    }
  });

  test("a trunk straight ahead, or a goal inside one, is skirted and the run arrives", () => {
    for (const [tx, tz] of [[0, -18], [0, -23.5]] as const) { // through the trunk at (0, -24), then into it
      const s = sim(13);
      s.x = 0; s.z = -31;
      planTo(s, tx, tz);
      s.state = "run";
      s.after = "hide";
      let n = 0;
      for (; n < 400 && s.state === "run"; n++) stepSasquatch(s, DT, world({ ax: 200, az: 200 }));
      expect(s.state as string).toBe("hidden");
      expect(n * DT).toBeLessThan(10);
    }
  });

  test("staged beats play in front of the camera: a peek 6..18 m off in its view cone, a run across it", () => {
    const w = world({ ax: 0, az: -10, camX: 0, camZ: -4, fwdX: 0, fwdZ: -1 });
    const s = sim(17);
    expect(forceSasquatch(s, "peek", w)).toBe(true);
    const d = Math.hypot(s.x - w.ax, s.z - w.az), vx = s.x - w.camX, vz = s.z - w.camZ;
    expect(d).toBeGreaterThanOrEqual(6);
    expect(d).toBeLessThanOrEqual(18);
    expect((vx * w.fwdX + vz * w.fwdZ) / Math.hypot(vx, vz)).toBeGreaterThan(STAGE_COS_LOOSE);
    expect(forceSasquatch(s, "run", w)).toBe(true);
    // it starts out to one side, crosses the view axis STAGE_RUN_DEPTH m ahead, and ends out the other side
    expect(Math.abs(s.x)).toBeCloseTo(STAGE_RUN_SIDE, 3);
    const xs: number[] = [];
    for (let i = 0; i < 200 && s.state === "run"; i++) { stepSasquatch(s, DT, w); xs.push(s.x); }
    expect(Math.min(...xs)).toBeLessThan(-STAGE_RUN_SIDE + 1);
    expect(Math.max(...xs)).toBeGreaterThan(STAGE_RUN_SIDE - 1);
  });

  test("it flees when the avatar comes close while it peeks", () => {
    const s = sim(2);
    const w = world();
    expect(forceSasquatch(s, "peek", w)).toBe(true);
    // a staged beat holds its ground...
    stepSasquatch(s, DT, world({ ax: s.x + 2, az: s.z }));
    expect(s.state).toBe("peek");
    // ...a sighting of its own does not
    s.staged = false;
    stepSasquatch(s, DT, world({ ax: s.x + 2, az: s.z }));
    expect(s.state).toBe("run");
    expect(s.after).toBe("hide");
  });
});

describe("arrows", () => {
  test("arrows never hurt it: caught, glancing off or dodged, then it runs", () => {
    const s = sim(21);
    const w = world();
    const seen = new Set<string>();
    for (let i = 0; i < 200; i++) {
      forceSasquatch(s, "drink", w);
      expect(arrowTest(s, s.x - 10, 1.4, s.z, s.x + 10, 1.4, s.z)).toBe(2);
      expect(arrowTest(s, s.x - 10, 1.4, s.z + 2, s.x + 10, 1.4, s.z + 2)).toBe(1);
      const body = i % 2 === 0;
      const r = shotAt(s, body ? "body" : "near", w);
      expect(r).not.toBeNull();
      if (body) expect(["catch", "glance"]).toContain(r!);
      else expect(r).toBe("dodge");
      seen.add(r!);
      run(s, REACT_S + 0.1, w);
      expect(s.state).toBe("run");
    }
    expect(seen).toEqual(new Set(["catch", "glance", "dodge"]));
    expect(s.save.shots).toBe(200);
    forceSasquatch(s, "hide", w);
    expect(arrowTest(s, s.x - 10, 1.4, s.z, s.x + 10, 1.4, s.z)).toBe(0);
    expect(shotAt(s, "body", w)).toBeNull();
  });
});

describe("the theft", () => {
  test("pickLoot takes only what the house holds, at most LOOT_MAX, no repeats", () => {
    const r = sqRand(4);
    const cands: SqLoot[] = [{ kind: "find", id: "e1" }, { kind: "find", id: "e2" }, { kind: "food", item: FOOD }, { kind: "find", id: "e1" }];
    expect(pickLoot([], r)).toEqual([]);
    const sizes = new Set<number>();
    for (let i = 0; i < 300; i++) {
      const n = 1 + (i % 4);
      const got = pickLoot(cands.slice(0, n), r);
      sizes.add(got.length);
      expect(got.length).toBeGreaterThanOrEqual(1);
      expect(got.length).toBeLessThanOrEqual(LOOT_MAX);
      for (const g of got) expect(cands.slice(0, n)).toContainEqual(g);
      expect(new Set(got.map((g) => JSON.stringify(g))).size).toBe(got.length);
    }
    expect(sizes).toEqual(new Set([1, 2]));
  });

  test("shot at, it later borrows from the house while the avatar is away and leaves a warning", () => {
    const s = sim(31);
    const near = world({ ax: 0, az: 8 });
    forceSasquatch(s, "drink", near);
    shotAt(s, "body", near);
    expect(s.grudge).toBeGreaterThan(0);
    // at the door the grudge waits
    expect(until(s, "steal", 120, near)).toBe(false);
    const away = world({ ax: 0, az: -20 });
    expect(until(s, "steal", 200, away)).toBe(true);
    expect(s.state).toBe("steal");
    expect(until(s, "warn", 5, away)).toBe(true);
    expect(s.save.warn).toEqual({ x: PLACE.sign.x, z: PLACE.sign.z, yaw: PLACE.sign.yaw });
  });

  test("the stash keeps distinct things, at most STASH_MAX", () => {
    let save = DEFAULT_SASQUATCH;
    for (let i = 0; i < 20; i++) save = stashLoot(save, [{ kind: "find", id: `e${i}` }, { kind: "find", id: "e0" }]);
    expect(save.stash.length).toBe(STASH_MAX);
    expect(new Set(save.stash.map((l) => (l.kind === "find" ? l.id : l.item.id))).size).toBe(STASH_MAX);
  });
});

describe("friendship", () => {
  test("only a Leviathan-class monster makes it a friend", () => {
    expect(befriend(DEFAULT_SASQUATCH, "largemouth-bass")).toBe(DEFAULT_SASQUATCH);
    expect(befriend(DEFAULT_SASQUATCH, "old-moss")).toBe(DEFAULT_SASQUATCH);
    expect(befriend(DEFAULT_SASQUATCH, "no-such-fish")).toBe(DEFAULT_SASQUATCH);
    for (const style of STYLES) for (const m of MONSTERS[style]) {
      const f = befriend({ ...DEFAULT_SASQUATCH, warn: { x: 1, z: 2, yaw: 0 } }, m.id);
      expect(f.friend).toBe(true);
      expect(f.warn).toBeNull();
    }
  });

  test("a stranger never comes to the fire; a friend walks in, sits, hands back the stash and beams after the meal", () => {
    const fire = world({ ax: -5.6, az: 10.6, fireLit: true, spitFood: true });
    const stash: SqLoot[] = [{ kind: "find", id: "e7" }, { kind: "food", item: FOOD }];
    const stranger = sim(41, { ...DEFAULT_SASQUATCH, stash });
    expect(until(stranger, "sit", 120, fire)).toBe(false);
    expect(forceSasquatch(stranger, "campfire", fire)).toBe(false);

    const s = sim(41, befriend({ ...DEFAULT_SASQUATCH, stash }, "king-gator"));
    expect(s.save.friend).toBe(true);
    expect(faceOf(s)).toBe("friend");
    expect(until(s, "return", 120, fire)).toEqual(stash);
    expect(s.state).toBe("sit");
    expect(s.save.stash).toEqual([]);
    expect(faceOf(s)).toBe("friend");
    expect(shareMeal(s)).toBe(true);
    expect(faceOf(s)).toBe("beam");
    expect(s.save.meals).toBe(1);
    // the fire goes out: it walks off
    stepSasquatch(s, DT, { ...fire, fireLit: false });
    expect(s.state).toBe("walk");
    expect(shareMeal(s)).toBe(false);
  });
});

describe("the house thud", () => {
  test("thuds shake the camera only with motion on; the startle runs either way", () => {
    const s = sim(51);
    const w = world({ ax: 0, az: 1, inCabin: true });
    expect(forceSasquatch(s, "thud", w)).toBe(true);
    expect(until(s, "thud", STOMP_THUDS[0]! + 0.2, w)).toBe(true);
    stepSasquatch(s, DT, w);
    expect(shakeOf(s, true)).toBeGreaterThan(0);
    expect(shakeOf(s, false)).toBe(0);
    expect(startleOf(s)).toBeGreaterThan(0);
    run(s, 3, { ...w, inCabin: false, ax: 200, az: 200 }); // past the last thud and its shake
    expect(shakeOf(s, true)).toBe(0);
  });
});

describe("the save", () => {
  test("key and tolerant parse", () => {
    expect(SASQUATCH_KEY).toBe("lucid.kgw.sasquatch.v1");
    expect(parseSasquatch(null)).toEqual(DEFAULT_SASQUATCH);
    expect(parseSasquatch("{oops")).toEqual(DEFAULT_SASQUATCH);
    expect(parseSasquatch([1, 2])).toEqual(DEFAULT_SASQUATCH);
    expect(parseSasquatch({ seen: 3 })).toEqual({ ...DEFAULT_SASQUATCH, seen: 3 });
    const raw = {
      v: 1, seen: 4, prints: -2, shots: 2.5, friend: "yes", meals: 1,
      stash: [{ kind: "find", id: "e12" }, { kind: "find", id: "e12" }, { kind: "find", id: "../x" }, { kind: "food", item: FOOD }, { kind: "food", item: { id: "bad" } }, 7],
      warn: { x: 1, z: 6, yaw: 3 },
    };
    const p = parseSasquatch(JSON.stringify(raw));
    expect(p).toEqual({ v: 1, seen: 4, prints: 0, shots: 0, friend: false, meals: 1, stash: [{ kind: "find", id: "e12" }, { kind: "food", item: FOOD }], warn: { x: 1, z: 6, yaw: 3 } });
    expect(parseSasquatch({ ...raw, friend: true }).warn).toBeNull();
    expect(parseSasquatch(JSON.stringify(p))).toEqual(p);
  });
});
