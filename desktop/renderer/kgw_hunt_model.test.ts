// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG16 (ADR-0721): bow hunting's pure half: spawns inside the area, alert and flee, the draw, easy aim's cone,
// the arrow's path, capsule hits (easy versus expert), arrows past range, down to gone, respawns and the options.

import { describe, expect, test } from "bun:test";
import { GAME_BODY, type AnimalView, type HuntArea, type Vec3 } from "./kgw_camp_types.ts";
import {
  aimAssist, ARROW_FADE_S, ARROW_MAX_DIST, DEFAULT_HUNT_OPTIONS, DOWN_S, DRAW_T, GAME, gameDef, GONE_S, GRAVITY, hitMult, hitParam,
  HUNT_PREFS_KEY, loose, newHunt, parseHuntOptions, pathOf, RESPAWN_FAR, seededRand, startDraw, stepHunt, stopDraw, TROPHY_SCALE,
  type HuntAnimal, type HuntEvent, type HuntOptions, type HuntState,
} from "./kgw_hunt_model.ts";

const DT = 0.05;
const EASY: HuntOptions = DEFAULT_HUNT_OPTIONS;
const EXPERT: HuntOptions = { v: 1, easy: false, path: true, slow: true };
const open = (cx = 0, cz = 0, r = 40): HuntArea => ({ cx, cz, r, canStand: () => true });
const far = { x: 500, z: 500, moving: false };
const deg = (d: number): number => (d * Math.PI) / 180;
const angle = (a: Vec3, b: Vec3): number => {
  const d = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) / (Math.hypot(...a) * Math.hypot(...b));
  return Math.acos(Math.max(-1, Math.min(1, d)));
};

/** A hunt with exactly one grazing animal, placed. */
function one(species: HuntAnimal["species"], x: number, z: number, yaw = 0): { s: HuntState; a: HuntAnimal } {
  const s = newHunt("ozarks", open(), 7);
  const a: HuntAnimal = {
    id: 99, species, x, z, yaw, state: "graze", speed: 0, t: 0, lb: 100, scale: 1, rarity: "uncommon", trophy: false,
    tx: x, tz: z, dur: 1e6, calm: 0,
  };
  s.animals.length = 0;
  s.pending.length = 0;
  s.animals.push(a);
  return { s, a };
}

function run(s: HuntState, secs: number, hunter: { x: number; z: number; moving: boolean }, rand = seededRand(3)): HuntEvent[] {
  const all: HuntEvent[] = [];
  for (let t = 0; t < secs - 1e-9; t += DT) all.push(...stepHunt(s, DT, hunter, rand));
  return all;
}

describe("spawns", () => {
  test("three to five animals, inside the area, on open ground, of the place's species", () => {
    // only the west half of the disk is open ground
    const area: HuntArea = { cx: 5, cz: -3, r: 20, canStand: (x) => x <= 5 };
    for (const style of ["florida", "ozarks", "island"] as const) {
      for (let seed = 1; seed <= 30; seed++) {
        const s = newHunt(style, area, seed);
        expect(s.animals.length).toBeGreaterThanOrEqual(3);
        expect(s.animals.length).toBeLessThanOrEqual(5);
        for (const a of s.animals) {
          expect(Math.hypot(a.x - area.cx, a.z - area.cz)).toBeLessThanOrEqual(area.r);
          expect(area.canStand(a.x, a.z, 0.1)).toBe(true);
          expect(gameDef(a.species).styles).toContain(style);
          const g = gameDef(a.species);
          expect(a.lb).toBeGreaterThanOrEqual(g.lb[0]);
          expect(a.lb).toBeLessThanOrEqual(g.lb[1]);
        }
      }
    }
  });

  test("trophies are deer or boar, legendary, top weight, scale 1.2", () => {
    let trophies = 0;
    for (let seed = 1; seed <= 400; seed++) {
      for (const a of newHunt("ozarks", open(), seed).animals) {
        if (!a.trophy) {
          expect(a.scale).toBeGreaterThanOrEqual(0.8);
          expect(a.scale).toBeLessThanOrEqual(1.1);
          continue;
        }
        trophies++;
        expect(a.species === "deer" || a.species === "boar").toBe(true);
        expect(a.rarity).toBe("legendary");
        expect(a.lb).toBe(gameDef(a.species).lb[1]);
        expect(a.scale).toBe(TROPHY_SCALE);
      }
    }
    expect(trophies).toBeGreaterThan(0);
  });

  test("the table covers every species once", () => {
    expect(GAME.map((g) => g.id).sort()).toEqual(["boar", "deer", "fowl", "rabbit", "turkey"]);
    expect(gameDef("fowl").styles).toEqual(["island"]);
  });
});

describe("alert and flee", () => {
  test("a moving hunter inside alertR startles it; a still one at the same spot does not", () => {
    const r = gameDef("deer").alertR;
    const still = one("deer", 0, 0);
    expect(stepHunt(still.s, DT, { x: r * 0.8, z: 0, moving: false }, seededRand(1)).some((e) => e.kind === "alert")).toBe(false);
    expect(still.a.state).toBe("graze");
    const moving = one("deer", 0, 0);
    const ev = stepHunt(moving.s, DT, { x: r * 0.8, z: 0, moving: true }, seededRand(1));
    expect(ev).toContainEqual({ kind: "alert", animal: 99 });
    expect(moving.a.state).toBe("alert");
    // standing still inside half the radius startles it too
    const close = one("deer", 0, 0);
    stepHunt(close.s, DT, { x: r * 0.4, z: 0, moving: false }, seededRand(1));
    expect(close.a.state).toBe("alert");
  });

  test("it flees away from the hunter for 4 to 6 s, then settles", () => {
    const { s, a } = one("deer", 0, 0);
    const hunter = { x: 6, z: 0, moving: true };
    const rand = seededRand(5);
    let t = 0;
    while (a.state !== "flee" && t < 3) { stepHunt(s, DT, hunter, rand); t += DT; }
    expect(a.state).toBe("flee");
    run(s, 1.5, hunter, rand);
    expect(a.x).toBeLessThan(-2);
    expect(Math.hypot(a.x - hunter.x, a.z - hunter.z)).toBeGreaterThan(8);
    let fled = 1.5;
    while (a.state === "flee" && fled < 10) { stepHunt(s, DT, far, rand); fled += DT; }
    expect(fled).toBeGreaterThanOrEqual(4 - DT);
    expect(fled).toBeLessThanOrEqual(6 + 2 * DT);
    expect(a.state).toBe("graze");
  });

  test("an arrow landing within 3 m startles it", () => {
    const { s, a } = one("turkey", 0, 8);
    startDraw(s);
    run(s, 1, far);
    // aimed down at the ground 2 m in front of it
    const dir: Vec3 = [0, -1.5, 6];
    expect(loose(s, { origin: [0, 1.5, 0], dir }, EXPERT)).not.toBeNull();
    const ev = run(s, 1, far);
    expect(ev.some((e) => e.kind === "miss")).toBe(true);
    expect(ev).toContainEqual({ kind: "alert", animal: a.id });
  });
});

describe("the bow", () => {
  test("the draw grows to 1 over 0.9 s, and stopDraw lets it down", () => {
    const { s } = one("deer", 0, 30);
    startDraw(s);
    run(s, DRAW_T / 2, far);
    expect(s.draw).toBeCloseTo(0.5, 1);
    run(s, DRAW_T, far);
    expect(s.draw).toBe(1);
    stopDraw(s);
    expect(s.drawing).toBe(false);
    expect(s.draw).toBe(0);
  });

  test("no shot under 0.15 draw", () => {
    const { s } = one("deer", 0, 30);
    startDraw(s);
    run(s, 0.1, far);
    expect(loose(s, { origin: [0, 1.5, 0], dir: [0, 0, 1] }, EASY)).toBeNull();
    expect(s.arrows.length).toBe(0);
    expect(s.drawing).toBe(false);
    // not drawing at all
    expect(loose(s, { origin: [0, 1.5, 0], dir: [0, 0, 1] }, EASY)).toBeNull();
  });

  test("a full draw shoots at 38 m/s", () => {
    const { s } = one("deer", 0, 30);
    startDraw(s);
    run(s, 1, far);
    const r = loose(s, { origin: [0, 1.5, 0], dir: [0, 0, 2] }, EASY);
    expect(r).not.toBeNull();
    expect(Math.hypot(r!.vx, r!.vy, r!.vz)).toBeCloseTo(38, 6);
  });

  test("the path falls under gravity and ends on the ground or at 40 m", () => {
    const aim = { origin: [0, 1.5, 0] as Vec3, dir: [0, 0, 1] as Vec3 };
    const p = pathOf(aim, 1, 60);
    expect(p.length % 3).toBe(0);
    for (let i = 4; i < p.length; i += 3) expect(p[i]!).toBeLessThan(p[i - 3]!);
    const last = p.length - 3;
    const reach = Math.hypot(p[last]!, p[last + 1]! - 1.5, p[last + 2]!);
    expect(p[last + 1] === 0 || reach <= 40 + 1e-9).toBe(true);
    // a half draw drops sooner: it lands nearer
    const half = pathOf(aim, 0.5, 60);
    expect(half[half.length - 1]!).toBeLessThan(p[p.length - 1]!);
    expect(half[half.length - 2]!).toBe(0);
    // the drop after 1 s of flight at 38 m/s matches g t^2 / 2
    const out: number[] = [];
    pathOf({ origin: [0, 100, 0], dir: [0, 0, 1] }, 1, 41, out);
    const k = out.findIndex((v, i) => i % 3 === 2 && v >= 38 - 1e-6);
    expect(100 - out[k - 1]!).toBeCloseTo(GRAVITY / 2, 1);
  });
});

describe("hits", () => {
  const deer: AnimalView = { id: 1, species: "deer", x: 0, z: 0, yaw: 0, state: "graze", speed: 0, t: 0, lb: 120, scale: 1 };
  const b = GAME_BODY.deer;

  test("a shot through the body's center hits; one beside it misses", () => {
    expect(hitParam(deer, -2, b.cy, 0, 2, b.cy, 0, 1)).toBeCloseTo(0.5, 3);
    // along the body, off to the side by 1.3 x its radius
    expect(hitParam(deer, b.r * 1.3, b.cy, -3, b.r * 1.3, b.cy, 3, 1)).toBe(-1);
    // the head sphere
    expect(hitParam(deer, -2, b.hy, b.hz, 2, b.hy, b.hz, 1)).toBeGreaterThan(0);
  });

  test("easy aim's hit radius is larger than expert's", () => {
    expect(hitMult("deer", true)).toBe(1.5);
    expect(hitMult("rabbit", true)).toBe(1.8);
    expect(hitMult("fowl", true)).toBe(1.8);
    expect(hitMult("boar", false)).toBe(1);
    const x = b.r * 1.3;
    expect(hitParam(deer, x, b.cy, -3, x, b.cy, 3, hitMult("deer", false))).toBe(-1);
    expect(hitParam(deer, x, b.cy, -3, x, b.cy, 3, hitMult("deer", true))).toBeGreaterThanOrEqual(0);
  });

  test("a loosed arrow downs the animal; it is gone 2.5 s later and leaves the list", () => {
    const { s, a } = one("deer", 0, 12, Math.PI / 2);
    startDraw(s);
    run(s, 1, far);
    loose(s, { origin: [0, b.cy, 0], dir: [0, 0.03, 1] }, EXPERT);
    let ev: HuntEvent[] = [];
    let t = 0;
    while (!ev.some((e) => e.kind === "hit") && t < 2) { ev = stepHunt(s, DT, far, seededRand(2)); t += DT; }
    expect(ev).toContainEqual({ kind: "hit", animal: a.id, arrow: 1 });
    expect(a.state).toBe("down");
    expect(s.arrows[0]!.state).toBe("hit");
    run(s, DOWN_S - 0.1, far);
    expect(a.state).toBe("down");
    expect(run(s, 0.2, far)).toContainEqual({ kind: "gone", animal: a.id });
    expect(a.state).toBe("gone");
    run(s, GONE_S + 0.1, far);
    expect(s.animals).not.toContain(a);
    expect(s.pending.length).toBe(1);
  });

  test("an arrow past 60 m is removed with a miss; one in the ground stays stuck, then fades", () => {
    const { s } = one("deer", 30, -30);
    startDraw(s);
    run(s, 1, far);
    const r = loose(s, { origin: [0, 1.5, 0], dir: [0, Math.tan(deg(30)), 1] }, EXPERT)!;
    let ev: HuntEvent[] = [];
    let t = 0;
    while (s.arrows.length && t < 5) { ev = stepHunt(s, DT, far, seededRand(2)); t += DT; }
    expect(s.arrows.length).toBe(0);
    expect(ev).toContainEqual({ kind: "miss", arrow: r.id });
    expect(Math.hypot(r.x, r.y - 1.5, r.z)).toBeGreaterThan(ARROW_MAX_DIST - 3);
    expect(r.y).toBeGreaterThan(0);

    startDraw(s);
    run(s, 1, far);
    const g = loose(s, { origin: [0, 1.5, 0], dir: [0, -0.2, 1] }, EXPERT)!;
    run(s, 1, far);
    expect(g.state).toBe("stuck");
    expect(g.y).toBe(0);
    expect(s.arrows.some((x) => x.id === g.id)).toBe(true);
    run(s, ARROW_FADE_S, far);
    expect(s.arrows.length).toBe(0);
  });
});

describe("easy aim", () => {
  test("a dir inside the 7 degree cone snaps two thirds of the way; outside it stays", () => {
    const { s, a } = one("deer", 0, 20);
    const origin: Vec3 = [0, GAME_BODY.deer.cy, 0];
    const center: Vec3 = [0, 0, 1];
    const inside: Vec3 = [Math.sin(deg(5)), 0, Math.cos(deg(5))];
    const r = aimAssist(s, { origin, dir: inside }, EASY);
    expect(r.target).toBe(a.id);
    expect(angle(r.dir, center)).toBeCloseTo(deg(5) / 3, 4);
    const outside: Vec3 = [Math.sin(deg(10)), 0, Math.cos(deg(10))];
    const o = aimAssist(s, { origin, dir: outside }, EASY);
    expect(o.target).toBeNull();
    expect(o.dir).toEqual(outside);
    // expert aim never snaps
    const x = aimAssist(s, { origin, dir: inside }, EXPERT);
    expect(x.target).toBeNull();
    expect(x.dir).toEqual(inside);
    // a downed animal is not a target
    a.state = "down";
    expect(aimAssist(s, { origin, dir: inside }, EASY).target).toBeNull();
  });
});

describe("respawns", () => {
  test("a new animal comes 6 to 12 s after one leaves, at least 14 m from the hunter", () => {
    for (let seed = 1; seed <= 8; seed++) {
      const { s, a } = one("rabbit", 3, 3);
      a.state = "gone";
      a.t = 0;
      const hunter = { x: 0, z: 0, moving: false };
      const rand = seededRand(seed);
      run(s, GONE_S + DT, hunter, rand);
      expect(s.animals.length).toBe(0);
      let t = 0;
      let born: HuntEvent | undefined;
      while (!born && t < 14) {
        born = stepHunt(s, DT, hunter, rand).find((e) => e.kind === "spawn");
        t += DT;
      }
      expect(born).toBeDefined();
      expect(t).toBeGreaterThanOrEqual(6 - 2 * DT);
      expect(t).toBeLessThanOrEqual(12 + DT);
      const n = s.animals[0]!;
      expect(n.id).toBe(born!.animal!);
      expect(Math.hypot(n.x - hunter.x, n.z - hunter.z)).toBeGreaterThanOrEqual(RESPAWN_FAR);
      expect(s.pending.length).toBe(0);
    }
  });
});

describe("options", () => {
  test("parsing falls back to the defaults", () => {
    expect(HUNT_PREFS_KEY).toBe("lucid.kgw.huntpro.v1");
    expect(DEFAULT_HUNT_OPTIONS).toEqual({ v: 1, easy: true, path: true, slow: true });
    expect(parseHuntOptions(undefined)).toEqual(DEFAULT_HUNT_OPTIONS);
    expect(parseHuntOptions("not json")).toEqual(DEFAULT_HUNT_OPTIONS);
    expect(parseHuntOptions([true])).toEqual(DEFAULT_HUNT_OPTIONS);
    expect(parseHuntOptions({ v: 2, easy: false })).toEqual(DEFAULT_HUNT_OPTIONS);
    expect(parseHuntOptions(JSON.stringify({ v: 1, easy: false }))).toEqual({ v: 1, easy: false, path: true, slow: true });
    expect(parseHuntOptions({ v: 1, easy: "no", path: false, slow: false })).toEqual({ v: 1, easy: true, path: false, slow: false });
  });
});
